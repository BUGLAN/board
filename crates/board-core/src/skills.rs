//! skills 共用库（PRD §10.16「共用配置」、§9「board skills」）：服务端存一份 skill，各台机器的 board host 同步到本机 agent 读 skill 的目录。
//!
//! - 每个 skill 是一个目录：`SKILL.md` 加上它带的文件，合计最大 [`MAX_BYTES`]。传输时每个文件一项：相对路径、可不可执行、base64 内容。
//! - 版本号是内容的哈希（[`pack_version`]：按路径排序后对路径、可执行位、内容做 SHA-256，取前 12 位），同样的内容各处算出来一样。
//! - 记录更新时间、谁上传的、从哪里（哪台机器、界面）上传的。
//! - `board-skills` 是固定的一项：内容随服务端版本（编译服务端时打包进去，见 board-server），不存进这张表，不能删、不能手动改。
//! - 库变了算机器有变化（hosts 版本加一）：在线的 board host 马上重新取任务，看到新的库就同步。

use crate::store::{R, W};
use crate::{BoardError, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA: &str = r#"
-- skills 共用库（board-skills 不在这里：它随服务端版本，见 board-server）
CREATE TABLE IF NOT EXISTS skills (
  name       TEXT PRIMARY KEY,
  version    TEXT NOT NULL,             -- 内容的哈希（pack_version）
  size       INTEGER NOT NULL,          -- 所有文件的字节数
  files      TEXT NOT NULL,             -- JSON：[{path, exec, data(base64)}]，按路径排序
  updated_at INTEGER NOT NULL,
  by_name    TEXT NOT NULL,             -- 谁上传的：登录的账号、令牌名称
  source     TEXT NOT NULL              -- 从哪里：机器名、「界面」
);
"#;

/// 一个 skill 合计最大多少字节
pub const MAX_BYTES: usize = 5 * 1024 * 1024;
/// 随服务端版本的那一个
pub const BUILTIN: &str = "board-skills";
/// 同步装上的 skill 目录里放的标记文件（记下名称和版本）：没有它的同名目录是本机自己的，不覆盖
pub const MARK: &str = ".board-sync";

/// 一个文件
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    /// 相对 skill 目录的路径，用 `/` 分隔
    pub path: String,
    /// 可执行（scripts/board 这类）
    #[serde(default)]
    pub exec: bool,
    /// base64 编码的内容
    pub data: String,
}

/// 库里的一个 skill（不带内容）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub name: String,
    pub version: String,
    pub size: i64,
    /// 文件数
    pub files: i64,
    pub updated_at: i64,
    pub by: String,
    pub source: String,
    /// board-skills：随服务端版本，不能删、不能改
    #[serde(default)]
    pub builtin: bool,
    /// SKILL.md 里声明要的环境变量（[`declared_env`]）：界面据此标出还没配的
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<SkillEnv>,
}

/// skill 在 SKILL.md 开头声明要的一个环境变量
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEnv {
    pub name: String,
    /// 像密钥：名字里有 KEY、TOKEN、SECRET、PASSWORD 这类，或者是 OpenClaw 的 primaryEnv
    #[serde(default)]
    pub secret: bool,
    /// 说明（Hermes 的 help、prompt、required_for）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
}

/// 名字像密钥（和界面「名字像密钥的默认标成密钥」同一条规则）
pub fn looks_secret(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL"].iter().any(|w| up.contains(w))
}

/// SKILL.md 开头 `---` 之间的那段 YAML
fn frontmatter(md: &str) -> Option<&str> {
    let s = md.strip_prefix('\u{feff}').unwrap_or(md);
    let rest = s.strip_prefix("---\n").or_else(|| s.strip_prefix("---\r\n"))?;
    let mut off = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some(&rest[..off]);
        }
        off += line.len();
    }
    None
}

/// SKILL.md 里声明要的环境变量。Agent Skills 规范没有这个字段，不自己定格式，照读两种现成的写法：
/// - Hermes Agent：顶层 `required_environment_variables: [{name, prompt, help, required_for}]`（旧写法 `prerequisites.env_vars`）
/// - OpenClaw：`metadata.openclaw.requires.env: [名字…]` 和 `metadata.openclaw.primaryEnv`（主要的那个 API key）；
///   `metadata` 可以是 YAML 映射，也可以是一行 JSON
///
/// 解析不了、没有声明时为空；名字不是 shell 变量名的跳过；同名的只留第一个
pub fn declared_env(md: &str) -> Vec<SkillEnv> {
    use yaml_rust2::{Yaml, YamlLoader};
    let Some(fm) = frontmatter(md) else { return vec![] };
    let Ok(docs) = YamlLoader::load_from_str(fm) else { return vec![] };
    let Some(doc) = docs.first() else { return vec![] };
    let mut out: Vec<SkillEnv> = vec![];
    let mut add = |name: &str, secret: bool, help: &str| {
        let name = name.trim();
        // 不是 shell 变量名、或者是 BOARD_*、PATH 这类不能在共用配置里设的：跳过
        if crate::envvars::check_key(name).is_err() {
            return;
        }
        if out.iter().any(|e| e.name == name) {
            return;
        }
        out.push(SkillEnv { name: name.into(), secret: secret || looks_secret(name), help: help.trim().into() });
    };
    // Hermes
    let hermes = match &doc["required_environment_variables"] {
        Yaml::Array(a) => Some(a),
        _ => doc["prerequisites"]["env_vars"].as_vec(),
    };
    for item in hermes.into_iter().flatten() {
        match item {
            Yaml::String(n) => add(n, false, ""),
            Yaml::Hash(_) => {
                if let Some(n) = item["name"].as_str() {
                    let help = ["help", "prompt", "required_for"].iter().find_map(|k| item[*k].as_str()).unwrap_or("");
                    add(n, false, help);
                }
            }
            _ => {}
        }
    }
    // OpenClaw：metadata 是 YAML 映射，或者一段 JSON 字符串
    let json = match &doc["metadata"] {
        Yaml::String(t) => serde_json::from_str::<serde_json::Value>(t).ok(),
        _ => None,
    };
    let oc_yaml = &doc["metadata"]["openclaw"];
    let primary = oc_yaml["primaryEnv"].as_str().map(str::to_string).or_else(|| json.as_ref().and_then(|j| j["openclaw"]["primaryEnv"].as_str().map(str::to_string)));
    let mut names: Vec<String> = oc_yaml["requires"]["env"].as_vec().map(|a| a.iter().filter_map(|y| y.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if let Some(j) = &json {
        names.extend(j["openclaw"]["requires"]["env"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
    }
    // primaryEnv（主要的 API key）排第一
    if let Some(p) = &primary {
        names.retain(|n| n != p);
        names.insert(0, p.clone());
    }
    for n in names {
        let is_primary = primary.as_deref() == Some(n.as_str());
        add(&n, is_primary, if is_primary { "primaryEnv" } else { "" });
    }
    out
}

/// 一组文件里 SKILL.md 声明的环境变量
pub fn env_of(files: &[SkillFile]) -> Vec<SkillEnv> {
    files.iter().find(|f| f.path == "SKILL.md").and_then(|f| unb64(&f.data).ok()).map(|d| declared_env(&String::from_utf8_lossy(&d))).unwrap_or_default()
}

/// 一个 skill 连同内容（`GET /api/skills/{名称}`）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillPack {
    #[serde(flatten)]
    pub info: SkillInfo,
    #[serde(rename = "content")]
    pub files: Vec<SkillFile>,
}

/// 一台机器上一个 agent 目录里一个 skill 的同步状态（board host 上报）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillState {
    pub skill: String,
    /// agent 标识（几个 agent 共用一个目录时各报一行）
    pub agent: String,
    /// 启动环境（WSL 里的写 wsl:<发行版>）
    #[serde(default)]
    pub env: String,
    /// skill 目录（显示用）
    pub dir: String,
    /// synced 已同步 | behind 版本落后 | local 本机有同名、不是同步装的，没有覆盖 | failed 失败
    pub state: String,
    /// 本机现在的版本（同步装的才有）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// 一台机器上各 agent 的 skill 目录里、不是同步装的 skill（board host 上报，界面「从机器导入」列出来选）。
/// 同名同版本、在几个目录里的合成一项；读不了、太大、名称不对的也报，写明原因，界面上不能选
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalSkill {
    pub name: String,
    /// 内容的版本号（和库里的算法一样，能直接比）；读不了时为空
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub size: i64,
    /// 在哪些 agent 的目录里
    #[serde(default)]
    pub agents: Vec<String>,
    /// 所在的 skill 目录（显示用，例如 ~/.claude/skills；WSL 里的写 WSL 里的写法），导入时用它找
    #[serde(default)]
    pub dirs: Vec<String>,
    /// 不能导入的原因（读不了、超过 5 MB、名称不对）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

pub fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    STANDARD.decode(s.trim()).map_err(|e| BoardError::usage(format!("文件内容不是 base64：{e}")))
}

/// skill 名称：小写字母、数字、`.`、`_`、`-`，以字母或数字开头，最长 64 个字符（也是目录名）
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(BoardError::usage(format!("skill 名称「{name}」不对：只能用小写字母、数字、.、_、-，以字母或数字开头，最长 64 个字符（就是目录名）")))
    }
}

/// 文件路径：相对路径、`/` 分隔、没有 `..` 和空段、不是标记文件
pub fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.split('/').any(|s| s.is_empty() || s == "." || s == "..")
        || path == MARK;
    if bad {
        Err(BoardError::usage(format!("文件路径不对：{path}")))
    } else {
        Ok(())
    }
}

/// 内容的版本号：按路径排序后对路径、可执行位、内容做 SHA-256，取前 12 位
pub fn pack_version(files: &[(String, bool, Vec<u8>)]) -> String {
    let mut sorted: Vec<&(String, bool, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut h = Sha256::new();
    for (p, x, d) in sorted {
        h.update(p.as_bytes());
        h.update([0, *x as u8, 0]);
        h.update((d.len() as u64).to_le_bytes());
        h.update(d);
    }
    h.finalize().iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// 校验一组文件（名称、路径、有 SKILL.md、不超过上限），解出内容，算版本号
pub fn decode(name: &str, files: &[SkillFile]) -> Result<(Vec<(String, bool, Vec<u8>)>, String, usize)> {
    check_name(name)?;
    let mut out = vec![];
    let mut size = 0usize;
    for f in files {
        check_path(&f.path)?;
        if out.iter().any(|(p, _, _): &(String, bool, Vec<u8>)| *p == f.path) {
            return Err(BoardError::usage(format!("文件写了两次：{}", f.path)));
        }
        let data = unb64(&f.data)?;
        size += data.len();
        if size > MAX_BYTES {
            return Err(BoardError::usage(format!("skill「{name}」超过 {} MB：放进库里的 skill 合计不能超过 {} MB（大文件不要放进 skill 目录）", MAX_BYTES / 1024 / 1024, MAX_BYTES / 1024 / 1024)));
        }
        out.push((f.path.clone(), f.exec, data));
    }
    if !out.iter().any(|(p, _, _)| p == "SKILL.md") {
        return Err(BoardError::usage(format!("skill「{name}」里没有 SKILL.md：上传的是 skill 目录本身（里面直接有 SKILL.md）")));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    let v = pack_version(&out);
    Ok((out, v, size))
}

fn info_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SkillInfo> {
    // 第 8 列是 SKILL.md 的 base64（只取这一个文件，不把整个 skill 读出来）
    let md: Option<String> = r.get(7)?;
    let env = md.and_then(|d| unb64(&d).ok()).map(|d| declared_env(&String::from_utf8_lossy(&d))).unwrap_or_default();
    Ok(SkillInfo {
        name: r.get(0)?,
        version: r.get(1)?,
        size: r.get(2)?,
        files: r.get(3)?,
        updated_at: r.get(4)?,
        by: r.get(5)?,
        source: r.get(6)?,
        builtin: false,
        env,
    })
}

fn pack_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SkillPack> {
    let files: String = r.get(3)?;
    let parsed: Vec<SkillFile> = serde_json::from_str(&files).unwrap_or_default();
    Ok(SkillPack {
        info: SkillInfo {
            name: r.get(0)?,
            version: r.get(1)?,
            size: r.get(2)?,
            files: parsed.len() as i64,
            updated_at: r.get(4)?,
            by: r.get(5)?,
            source: r.get(6)?,
            builtin: false,
            env: env_of(&parsed),
        },
        files: parsed,
    })
}

const INFO_COLS: &str = "name, version, size, json_array_length(files), updated_at, by_name, source, \
    (SELECT json_extract(value, '$.data') FROM json_each(files) WHERE json_extract(value, '$.path') = 'SKILL.md')";
const PACK_COLS: &str = "name, version, size, files, updated_at, by_name, source";

impl R<'_> {
    /// 库里的 skill（不含 board-skills），按名称
    pub fn skills(&self) -> Result<Vec<SkillInfo>> {
        let mut st = self.conn.prepare(&format!("SELECT {INFO_COLS} FROM skills ORDER BY name"))?;
        let rows = st.query_map([], info_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn skill(&self, name: &str) -> Result<Option<SkillPack>> {
        Ok(self.conn.query_row(&format!("SELECT {PACK_COLS} FROM skills WHERE name = ?1"), [name], pack_row).optional()?)
    }
}

impl W<'_> {
    /// 放进库里（同名的换成新版本）。内容没变时不动
    pub fn skill_put(&mut self, name: &str, files: &[SkillFile], by: &str, source: &str) -> Result<SkillInfo> {
        if name == BUILTIN {
            return Err(BoardError::usage("board-skills 随服务端版本，不能上传：升级服务端就会换成新版本"));
        }
        let (decoded, version, size) = decode(name, files)?;
        if let Some(old) = self.read().skill(name)? {
            if old.info.version == version {
                return Ok(old.info);
            }
        }
        let stored: Vec<SkillFile> = decoded.iter().map(|(p, x, d)| SkillFile { path: p.clone(), exec: *x, data: b64(d) }).collect();
        let by = if by.trim().is_empty() { "人" } else { by.trim() };
        let source = if source.trim().is_empty() { "界面" } else { source.trim() };
        self.tx.execute(
            "INSERT INTO skills (name, version, size, files, updated_at, by_name, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(name) DO UPDATE SET version = ?2, size = ?3, files = ?4, updated_at = ?5, by_name = ?6, source = ?7",
            params![name, version, size as i64, serde_json::to_string(&stored).unwrap_or_default(), self.now, by, source],
        )?;
        self.hosts_changed = true;
        self.config_changed = true;
        self.config_by = by.to_string();
        self.changed = true;
        Ok(SkillInfo { name: name.into(), version, size: size as i64, files: stored.len() as i64, updated_at: self.now, by: by.into(), source: source.into(), builtin: false, env: env_of(&stored) })
    }

    /// 从库里删掉；各台机器上同步装的那份随后被删掉
    pub fn skill_rm(&mut self, name: &str) -> Result<()> {
        if name == BUILTIN {
            return Err(BoardError::usage("board-skills 是固定的一项，不能删"));
        }
        if self.tx.execute("DELETE FROM skills WHERE name = ?1", [name])? == 0 {
            return Err(BoardError::new(crate::ErrorCode::NotFound, format!("库里没有 skill「{name}」")));
        }
        self.hosts_changed = true;
        self.config_changed = true;
        self.changed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, Store};

    fn f(path: &str, data: &[u8]) -> SkillFile {
        SkillFile { path: path.into(), exec: false, data: b64(data) }
    }

    #[test]
    fn names_paths_and_versions() {
        assert!(check_name("my-skill_2.x").is_ok());
        assert!(check_name("My Skill").is_err() && check_name("-x").is_err() && check_name("").is_err());
        for bad in ["/abs", "../x", "a/../b", "a//b", "a\\b", "C:x", MARK] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(check_path("scripts/board").is_ok());
        // 同样的内容不管顺序，版本一样；可执行位、内容不同时不一样
        let a = pack_version(&[("SKILL.md".into(), false, b"x".to_vec()), ("a".into(), true, b"y".to_vec())]);
        let b = pack_version(&[("a".into(), true, b"y".to_vec()), ("SKILL.md".into(), false, b"x".to_vec())]);
        let c = pack_version(&[("a".into(), false, b"y".to_vec()), ("SKILL.md".into(), false, b"x".to_vec())]);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 12);
    }

    #[test]
    fn put_replace_remove_and_limits() {
        let mut s = Store::open_in_memory().unwrap();
        let put = |s: &mut Store, name: &str, files: Vec<SkillFile>| s.write(1000, Origin::cli(), |w| w.skill_put(name, &files, "tok", "mbp"));
        let v1 = put(&mut s, "notes", vec![f("SKILL.md", b"# notes"), f("ref/a.md", b"a")]).unwrap();
        assert_eq!((v1.files, v1.size, v1.source.as_str(), v1.by.as_str()), (2, 8, "mbp", "tok"));
        // 同样内容再传：版本不变
        assert_eq!(put(&mut s, "notes", vec![f("ref/a.md", b"a"), f("SKILL.md", b"# notes")]).unwrap().version, v1.version);
        let v2 = put(&mut s, "notes", vec![f("SKILL.md", b"# notes v2")]).unwrap();
        assert_ne!(v2.version, v1.version);
        let pack = s.read(|r| r.skill("notes")).unwrap().unwrap();
        assert_eq!(pack.info.version, v2.version);
        assert_eq!(unb64(&pack.files[0].data).unwrap(), b"# notes v2");
        assert_eq!(s.read(|r| r.skills()).unwrap().len(), 1);
        // 没有 SKILL.md、超过 5 MB、board-skills、坏路径：拒绝
        assert!(put(&mut s, "x", vec![f("README.md", b"a")]).unwrap_err().message.contains("SKILL.md"));
        let big = vec![0u8; MAX_BYTES + 1];
        let e = put(&mut s, "big", vec![f("SKILL.md", b"a"), f("blob", &big)]).unwrap_err();
        assert!(e.message.contains("超过 5 MB"), "{}", e.message);
        assert!(put(&mut s, BUILTIN, vec![f("SKILL.md", b"a")]).is_err());
        assert!(put(&mut s, "x", vec![f("SKILL.md", b"a"), f("../evil", b"a")]).is_err());
        // 删掉
        s.write(2000, Origin::cli(), |w| w.skill_rm("notes")).unwrap();
        assert!(s.read(|r| r.skill("notes")).unwrap().is_none());
        assert_eq!(s.write(2000, Origin::cli(), |w| w.skill_rm("notes")).unwrap_err().code, crate::ErrorCode::NotFound);
        assert!(s.write(2000, Origin::cli(), |w| w.skill_rm(BUILTIN)).is_err());
    }

    #[test]
    fn list_counts_files_of_a_large_skill() {
        let mut s = Store::open_in_memory().unwrap();
        let big = vec![0u8; MAX_BYTES - 16];
        let put = s.write(1000, Origin::cli(), |w| w.skill_put("big", &[f("SKILL.md", b"a"), f("blob", &big)], "tok", "mbp")).unwrap();
        assert_eq!(put.files, 2);
        let list = s.read(|r| r.skills()).unwrap();
        let info = list.iter().find(|i| i.name == "big").unwrap();
        assert_eq!((info.files, info.size), (2, put.size));
        let pack = s.read(|r| r.skill("big")).unwrap().unwrap();
        assert_eq!(pack.files.len(), 2);
        assert_eq!(unb64(&pack.files.iter().find(|f| f.path == "blob").unwrap().data).unwrap().len(), big.len());
    }

    #[test]
    fn declared_env_reads_hermes_and_openclaw() {
        let hermes = "---\nname: gif\ndescription: x\nrequired_environment_variables:\n  - name: TENOR_API_KEY\n    prompt: Tenor API key\n    help: Get a key from https://example.com\n  - name: GIF_LIMIT\n    required_for: paging\n---\n# body\n";
        assert_eq!(
            declared_env(hermes),
            vec![
                SkillEnv { name: "TENOR_API_KEY".into(), secret: true, help: "Get a key from https://example.com".into() },
                SkillEnv { name: "GIF_LIMIT".into(), secret: false, help: "paging".into() },
            ]
        );
        // OpenClaw：一行 JSON；primaryEnv 排第一、算密钥
        let oc = "---\nname: sentry\ndescription: x\nmetadata: {\"openclaw\": {\"requires\": {\"bins\": [\"uv\"], \"env\": [\"SENTRY_ORG\", \"SENTRY_AUTH\"]}, \"primaryEnv\": \"SENTRY_AUTH\"}}\n---\n";
        let got = declared_env(oc);
        assert_eq!(got.iter().map(|e| (e.name.as_str(), e.secret)).collect::<Vec<_>>(), vec![("SENTRY_AUTH", true), ("SENTRY_ORG", false)]);
        // OpenClaw：多行 YAML 映射，CRLF
        let block = "---\r\nname: img\r\ndescription: x\r\nmetadata:\r\n  openclaw:\r\n    requires:\r\n      env:\r\n        - IMG_URL\r\n    primaryEnv: IMG_KEY\r\n---\r\n";
        assert_eq!(declared_env(block).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["IMG_KEY", "IMG_URL"]);
        // Hermes 旧写法
        let old = "---\nname: a\nprerequisites:\n  env_vars: [OLD_TOKEN]\n---\n";
        assert_eq!(declared_env(old)[0].name, "OLD_TOKEN");
    }

    #[test]
    fn declared_env_ignores_bad_input() {
        assert!(declared_env("# 没有开头的 YAML\n").is_empty());
        assert!(declared_env("---\nname: [坏的\n---\n").is_empty(), "YAML 解析不了时为空");
        assert!(declared_env("---\nname: a\ndescription: b\n---\n").is_empty());
        // 名字不对、Board 自己的、系统变量、重复的都跳过
        let md = "---\nrequired_environment_variables: [\"1BAD\", BOARD_URL, PATH, FOO, FOO]\n---\n";
        assert_eq!(declared_env(md).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["FOO"]);
    }

    #[test]
    fn listing_carries_declared_env() {
        let mut s = Store::open_in_memory().unwrap();
        let md = b"---\nname: mem\ndescription: x\nrequired_environment_variables:\n  - name: MEM_TOKEN\n---\n";
        s.write(1, Origin::ui(None), |w| w.skill_put("mem", &[f("SKILL.md", md), f("big.bin", &[0u8; 64])], "buglan", "mbp")).unwrap();
        let list = s.read(|r| r.skills()).unwrap();
        assert_eq!(list[0].env, vec![SkillEnv { name: "MEM_TOKEN".into(), secret: true, help: String::new() }]);
        assert_eq!(s.read(|r| r.skill("mem")).unwrap().unwrap().info.env, list[0].env);
    }
}
