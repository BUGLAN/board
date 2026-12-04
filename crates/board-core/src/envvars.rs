//! 共用环境变量：服务端存一份，派发时 board host 带给 agent 和它执行的命令（skill 的命令行要用的地址、令牌这类）。
//!
//! - 一项：名字、值、是不是密钥、范围（全局，或某个项目）。项目里的同名变量覆盖全局的（GitHub Copilot 的组织 / 仓库、
//!   Conductor 的用户 / 仓库都是这样两层，越具体越优先）。
//! - 名字是 shell 变量名（字母、数字、`_`，不以数字开头）；`BOARD`、`BOARD_*` 是 Board 自己用的，`PATH`、`HOME` 这类
//!   系统变量也不能在这里改。
//! - 密钥：列表接口只给末尾 4 位（[`EnvVar::masked`]）；完整的值只经 board host 的令牌接口
//!   （`GET /api/hosts/{名字}/env?project=<项目>`，只给这台机器上报时用的令牌）下发；修改时密钥留空保留原来的值。
//! - 不写进 agent 的配置文件，也不落盘：board host 每次派发现取，设在这次的 agent 进程上，所以没有「用服务器的 / 不改」开关。
//! - 删掉项目时，它的变量一起删掉。

use crate::store::{R, W};
use crate::{BoardError, ErrorCode, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

pub(crate) const SCHEMA: &str = r#"
-- 共用环境变量：project 为空是全局的
CREATE TABLE IF NOT EXISTS env_vars (
  key        TEXT NOT NULL,
  project    TEXT NOT NULL DEFAULT '',
  value      TEXT NOT NULL,
  secret     INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL,
  by_name    TEXT NOT NULL,
  PRIMARY KEY (key, project)
);
"#;

/// 名字最长多少个字符
pub const MAX_KEY: usize = 128;
/// 值最长多少字节
pub const MAX_VALUE: usize = 32 * 1024;
/// 最多多少项（全局和各项目合计）
pub const MAX_VARS: usize = 200;

/// 系统变量：在这里改会让 shell、agent 找不到命令或用户目录
const SYSTEM: &[&str] = &["PATH", "HOME", "SHELL", "USER", "LOGNAME", "PWD", "TMPDIR", "WSLENV", "USERPROFILE", "SYSTEMROOT", "COMSPEC", "PATHEXT"];

/// 一项（界面、命令行看到的是打过码的：密钥的值为空，只给末尾 4 位）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvVar {
    pub key: String,
    /// 项目标识；空 = 全局
    #[serde(default)]
    pub project: String,
    /// 值；列表接口里密钥的值是空的（看 tail）；保存时密钥留空表示保留原来的值
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub secret: bool,
    /// 密钥的末尾 4 位（只在列表接口里有）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub by: String,
}

/// 一个项目这次派发要带上的一项（board host 用：完整的值）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvValue {
    pub key: String,
    pub value: String,
    #[serde(default)]
    pub secret: bool,
}

/// 任务里带的索引（不带值）：board host 据此知道这次派发的项目有没有要带的，有才用令牌接口现取
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvIndex {
    pub key: String,
    #[serde(default)]
    pub project: String,
}

/// 名字：shell 变量名，不是 Board 自己用的、不是系统变量
pub fn check_key(key: &str) -> Result<()> {
    let ident = !key.is_empty()
        && key.len() <= MAX_KEY
        && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ident {
        return Err(BoardError::usage(format!("环境变量的名字「{key}」不对：只能用字母、数字、_，不能以数字开头，最长 {MAX_KEY} 个字符")));
    }
    let up = key.to_ascii_uppercase();
    if up == "BOARD" || up.starts_with("BOARD_") {
        return Err(BoardError::usage(format!("「{key}」不能用：BOARD、BOARD_ 开头的是 Board 自己用的")));
    }
    if SYSTEM.contains(&up.as_str()) {
        return Err(BoardError::usage(format!("「{key}」是系统变量，不能在这里改")));
    }
    Ok(())
}

fn tail(v: &str) -> String {
    let c: Vec<char> = v.chars().collect();
    c[c.len().saturating_sub(4)..].iter().collect()
}

impl EnvVar {
    /// 给界面、命令行看的：密钥只留末尾 4 位
    pub fn masked(&self) -> EnvVar {
        if self.secret {
            EnvVar { value: None, tail: self.value.as_deref().map(tail), ..self.clone() }
        } else {
            EnvVar { tail: None, ..self.clone() }
        }
    }
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<EnvVar> {
    Ok(EnvVar { key: r.get(0)?, project: r.get(1)?, value: Some(r.get(2)?), secret: r.get::<_, i64>(3)? != 0, tail: None, updated_at: r.get(4)?, by: r.get(5)? })
}

const COLS: &str = "key, project, value, secret, updated_at, by_name";

impl R<'_> {
    /// 全部（含密钥原文：界面用 [`EnvVar::masked`]）。按名字，同名的全局在前
    pub fn env_vars(&self) -> Result<Vec<EnvVar>> {
        let mut st = self.conn.prepare(&format!("SELECT {COLS} FROM env_vars ORDER BY key, project"))?;
        let rows = st.query_map([], row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 一个项目派发时带上的：全局的，再用这个项目自己的覆盖同名的。项目为空时只有全局的
    pub fn env_for(&self, project: &str) -> Result<Vec<EnvValue>> {
        let mut out: Vec<EnvValue> = vec![];
        for v in self.env_vars()? {
            if !v.project.is_empty() && v.project != project {
                continue;
            }
            let item = EnvValue { key: v.key.clone(), value: v.value.unwrap_or_default(), secret: v.secret };
            match out.iter_mut().find(|x| x.key == v.key) {
                // 同名：项目自己的覆盖全局的（按 project 排序，全局的先到）
                Some(x) if !v.project.is_empty() => *x = item,
                Some(_) => {}
                None => out.push(item),
            }
        }
        Ok(out)
    }

    pub fn env_index(&self) -> Result<Vec<EnvIndex>> {
        Ok(self.env_vars()?.into_iter().map(|v| EnvIndex { key: v.key, project: v.project }).collect())
    }

    fn env_var(&self, key: &str, project: &str) -> Result<Option<EnvVar>> {
        Ok(self.conn.query_row(&format!("SELECT {COLS} FROM env_vars WHERE key = ?1 AND project = ?2"), params![key, project], row).optional()?)
    }
}

impl W<'_> {
    /// 新增或修改一项（名字 + 范围定一项）。密钥留空时保留原来的值。返回打过码的
    pub fn env_put(&mut self, mut v: EnvVar, by: &str) -> Result<EnvVar> {
        v.key = v.key.trim().to_string();
        v.project = v.project.trim().to_string();
        check_key(&v.key)?;
        if !v.project.is_empty() {
            self.project_exists(&v.project)?;
        }
        let old = self.read().env_var(&v.key, &v.project)?;
        if old.is_none() {
            let n: i64 = self.tx.query_row("SELECT COUNT(*) FROM env_vars", [], |r| r.get(0))?;
            if n as usize >= MAX_VARS {
                return Err(BoardError::usage(format!("环境变量最多 {MAX_VARS} 项：先删掉不用的")));
            }
        }
        let value = match v.value.take().filter(|s| !s.is_empty()) {
            Some(s) => s,
            // 密钥留空：保留原来的值（原来也是密钥才行）
            None if v.secret => old.as_ref().filter(|o| o.secret).and_then(|o| o.value.clone()).ok_or_else(|| BoardError::usage(format!("环境变量「{}」还没有值", v.key)))?,
            None => return Err(BoardError::usage(format!("环境变量「{}」还没有值", v.key))),
        };
        if value.len() > MAX_VALUE {
            return Err(BoardError::usage(format!("环境变量「{}」的值太长：最多 {} KB", v.key, MAX_VALUE / 1024)));
        }
        if value.contains('\0') {
            return Err(BoardError::usage(format!("环境变量「{}」的值里不能有空字符", v.key)));
        }
        let by = if by.trim().is_empty() { "人".to_string() } else { by.trim().to_string() };
        let out = EnvVar { key: v.key, project: v.project, value: Some(value), secret: v.secret, tail: None, updated_at: self.now, by };
        if old.as_ref().is_some_and(|o| o.value == out.value && o.secret == out.secret) {
            return Ok(old.expect("上面看过").masked());
        }
        self.tx.execute(
            "INSERT INTO env_vars (key, project, value, secret, updated_at, by_name) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(key, project) DO UPDATE SET value = ?3, secret = ?4, updated_at = ?5, by_name = ?6",
            params![out.key, out.project, out.value, out.secret as i64, out.updated_at, out.by],
        )?;
        self.changed = true;
        Ok(out.masked())
    }

    pub fn env_rm(&mut self, key: &str, project: &str) -> Result<()> {
        if self.tx.execute("DELETE FROM env_vars WHERE key = ?1 AND project = ?2", params![key, project])? == 0 {
            let at = if project.is_empty() { "全局".to_string() } else { format!("项目 {project}") };
            return Err(BoardError::new(ErrorCode::NotFound, format!("{at}里没有环境变量「{key}」")));
        }
        self.changed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, Store};

    fn var(k: &str, project: &str, v: &str, secret: bool) -> EnvVar {
        EnvVar { key: k.into(), project: project.into(), value: Some(v.into()).filter(|s: &String| !s.is_empty()), secret, tail: None, updated_at: 0, by: String::new() }
    }

    fn board() -> crate::NewBoard {
        crate::NewBoard { name: "主白板".into(), key: "main".into(), desc: String::new() }
    }

    /// 两个项目：p1（测试用的）、p2（删 p1 时还剩一块白板）
    fn store() -> (Store, String) {
        let mut s = Store::open_in_memory().unwrap();
        s.write(0, Origin::ui(None), |w| {
            w.create_project("项目一", "p1", "", None, board())?;
            w.create_project("项目二", "p2", "", None, board())
        })
        .unwrap();
        (s, "p1".into())
    }

    #[test]
    fn key_rules() {
        assert!(check_key("FOO_TOKEN").is_ok());
        assert!(check_key("_x1").is_ok());
        for bad in ["", "1FOO", "FOO-BAR", "FOO BAR", "名字", "BOARD", "BOARD_URL", "board_x", "PATH", "Home", "WSLENV"] {
            assert!(check_key(bad).is_err(), "{bad} 应该被拒");
        }
        assert!(check_key(&"A".repeat(MAX_KEY + 1)).is_err());
    }

    #[test]
    fn secrets_are_masked_and_kept_when_left_empty() {
        let (mut s, _) = store();
        let out = s.write(1, Origin::ui(None), |w| w.env_put(var("API_TOKEN", "", "sk-123456789", true), "buglan")).unwrap();
        assert_eq!(out.value, None, "列表里密钥不给原文");
        assert_eq!(out.tail.as_deref(), Some("6789"));
        // 留空保存：保留原值
        s.write(2, Origin::ui(None), |w| w.env_put(var("API_TOKEN", "", "", true), "buglan")).unwrap();
        assert_eq!(s.read(|r| r.env_for("")).unwrap(), vec![EnvValue { key: "API_TOKEN".into(), value: "sk-123456789".into(), secret: true }]);
        // 新加的密钥不能留空；改成不是密钥时也要填值
        assert!(s.write(3, Origin::ui(None), |w| w.env_put(var("OTHER_TOKEN", "", "", true), "")).is_err());
        assert!(s.write(3, Origin::ui(None), |w| w.env_put(var("API_TOKEN", "", "", false), "")).is_err());
    }

    #[test]
    fn project_values_override_global() {
        let (mut s, p) = store();
        s.write(1, Origin::ui(None), |w| {
            w.env_put(var("ORG", "", "acme", false), "")?;
            w.env_put(var("URL", "", "https://a.example.com", false), "")?;
            w.env_put(var("ORG", &p, "acme-mobile", false), "")
        })
        .unwrap();
        let mine = s.read(|r| r.env_for(&p)).unwrap();
        assert_eq!(mine.iter().map(|v| (v.key.as_str(), v.value.as_str())).collect::<Vec<_>>(), vec![("ORG", "acme-mobile"), ("URL", "https://a.example.com")]);
        let other = s.read(|r| r.env_for("nope")).unwrap();
        assert_eq!(other.iter().find(|v| v.key == "ORG").unwrap().value, "acme", "别的项目用全局的");
    }

    #[test]
    fn unknown_project_is_rejected_and_deleting_a_project_drops_its_vars() {
        let (mut s, p) = store();
        assert!(s.write(1, Origin::ui(None), |w| w.env_put(var("ORG", "nope", "x", false), "")).is_err());
        s.write(1, Origin::ui(None), |w| {
            w.env_put(var("ORG", &p, "x", false), "")?;
            w.env_put(var("ORG", "", "g", false), "")
        })
        .unwrap();
        s.write(2, Origin::ui(None), |w| w.delete_project(&p)).unwrap();
        let left = s.read(|r| r.env_vars()).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].project, "");
    }

    #[test]
    fn remove_one_scope_only() {
        let (mut s, p) = store();
        s.write(1, Origin::ui(None), |w| {
            w.env_put(var("ORG", "", "g", false), "")?;
            w.env_put(var("ORG", &p, "x", false), "")
        })
        .unwrap();
        s.write(2, Origin::ui(None), |w| w.env_rm("ORG", &p)).unwrap();
        assert_eq!(s.read(|r| r.env_for(&p)).unwrap()[0].value, "g");
        assert!(s.write(3, Origin::ui(None), |w| w.env_rm("ORG", &p)).is_err(), "没有的报 NOT_FOUND");
    }
}
