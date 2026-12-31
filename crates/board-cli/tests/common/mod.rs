//! 集成测试的公共部分：每个测试起一个线上配置（GitHub 登录）的 board-server，令牌直接写进它的数据库，
//! CLI 通过 BOARD_URL + BOARD_TOKEN 连它。HOME 指向临时目录，测试不会读写开发者的 ~/.board/config.toml。
//! agent 名字要先 check（严格模式）：`Server::run` 第一次用一个名字时先替它 check。
#![allow(dead_code)]

use board_server::auth::{self, Auth, GitHub};
use board_server::{bind, serve_in_thread, AppState, Config};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// 配置路径文案：Windows 是 %USERPROFILE%\\.board\\config.toml，其他系统是 ~/.board/config.toml
pub fn config_shown() -> &'static str {
    if cfg!(windows) {
        r"%USERPROFILE%\.board\config.toml"
    } else {
        "~/.board/config.toml"
    }
}

pub struct Run {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Run {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|e| panic!("不是合法 JSON：{e}\n{}{}", self.out, self.err))
    }
    pub fn error_code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or_default().to_string()
    }
}

pub struct Server {
    pub url: String,
    /// 服务端的数据库（测试里直接写，例如新建标签、吊销令牌）
    pub db: PathBuf,
    pub token: String,
    /// 服务端实例（测试钩子，例如让下一次 /end 返回 502）
    pub state: AppState,
    /// CLI 进程的 HOME
    pub home: PathBuf,
    /// 用哪个令牌执行（默认是 self.token；测试里换成别的机器用的令牌）
    pub tok: String,
    /// 已经 check 过的名字
    checked: RefCell<HashSet<String>>,
    _dir: tempfile::TempDir,
}

pub fn start() -> Server {
    start_max_file(board_core::files::DEFAULT_MAX_BYTES)
}

/// 同 [`start`]，附件上限用 `max_file` 字节
pub fn start_max_file(max_file: usize) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("server.db");
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let cfg = Config {
        db: db.clone(),
        demo: false,
        serve_web: false,
        // 令牌认证不会访问 GitHub
        auth: Auth::GitHub(GitHub {
            client_id: "cid".into(),
            client_secret: "secret".into(),
            user: "buglan".into(),
            public_url: "https://board.test".into(),
            oauth_url: "http://127.0.0.1:9".into(),
            api_url: "http://127.0.0.1:9".into(),
        }),
        max_file,
    };
    let state = AppState::open(&cfg).unwrap();
    let l = bind(([127, 0, 0, 1], 0).into()).unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    serve_in_thread(state.clone(), cfg, l);
    let token = {
        let store = board_core::Store::open(&db).unwrap();
        auth::create_token_for(store.conn(), "test", None, board_core::now_ms()).unwrap().1
    };
    Server { url, db, tok: token.clone(), token, state, home, checked: RefCell::default(), _dir: dir }
}

impl Server {
    pub fn env(&self) -> Vec<(&'static str, String)> {
        vec![("BOARD_URL", self.url.clone()), ("BOARD_TOKEN", self.tok.clone())]
    }
    /// 以 agent `who` 在白板 default 上执行；第一次用这个名字时先 check
    pub fn run(&self, who: &str, args: &[&str]) -> Run {
        if !self.checked.borrow().contains(who) {
            let r = self.check(who);
            assert_eq!(r.code, 0, "check {who}：{}{}", r.out, r.err);
        }
        self.run_unchecked(who, args)
    }
    /// 不替它 check
    pub fn run_unchecked(&self, who: &str, args: &[&str]) -> Run {
        let mut env = self.env();
        env.push(("BOARD_AS", who.into()));
        env.push(("BOARD", "default".into()));
        board(&self.home, &env, args)
    }
    /// board check --as who
    pub fn check(&self, who: &str) -> Run {
        let r = board(&self.home, &self.env(), &["check", "--as", who, "--json"]);
        if r.code == 0 {
            self.checked.borrow_mut().insert(who.to_string());
        }
        r
    }
    /// 只带给定的环境变量执行（连接服务端的变量也要自己给）
    pub fn raw(&self, env: &[(&str, String)], args: &[&str]) -> Run {
        board(&self.home, env, args)
    }
    /// 同上，执行的是复制到临时目录里的 board（见 [`standalone_board`]）：测 `board update` 这类看自己装在哪里的命令
    pub fn raw_standalone(&self, env: &[(&str, String)], args: &[&str]) -> Run {
        let dir = tempfile::tempdir().unwrap();
        board_at(&standalone_board(dir.path()), &self.home, env, args, None)
    }
    /// 直接在服务端数据库里新建标签（标签只能在界面上新建）
    pub fn create_label(&self, name: &str) {
        self.create_label_as(name, false);
    }
    /// 同上，human_only 为 true 时是仅人可打的标签
    pub fn create_label_as(&self, name: &str, human_only: bool) {
        let mut store = board_core::Store::open(&self.db).unwrap();
        store
            .write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.create_label("default", name, None, human_only).map(|_| ()))
            .unwrap();
    }
    /// 把标签设为优先（界面上「管理标签」里的开关）
    pub fn set_priority(&self, name: &str) {
        let mut store = board_core::Store::open(&self.db).unwrap();
        let id = store.read(|r| r.labels("default")).unwrap().into_iter().find(|l| l.name == name).unwrap().id;
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.update_label("default", id, None, None, None, Some(true))).unwrap();
    }
    /// 像界面一样 PATCH 一块白板（GitHub 会话 Cookie + `x-board-client`）：只有人能改的字段用这个改。
    /// 会话直接写进服务端的库：测试不经过 GitHub 登录。返回 (状态码, 响应体)
    pub fn ui_patch(&self, path: &str, body: serde_json::Value) -> (u16, serde_json::Value) {
        use sha2::{Digest, Sha256};
        let sid = "test-ui-session";
        let hash: String = Sha256::digest(sid.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let store = board_core::Store::open(&self.db).unwrap();
        let now = board_core::now_ms();
        store
            .conn()
            .execute(
                "INSERT OR REPLACE INTO auth_sessions (hash, login, name, avatar, created_at, expires_at) VALUES (?1, 'buglan', 'buglan', '', ?2, ?3)",
                rusqlite::params![hash, now, now + 86_400_000],
            )
            .unwrap();
        drop(store);
        // 被拒绝（400、401 之类）也要拿到响应体里的错误码，不让 ureq 把它当成错误
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut res = agent
            .patch(&format!("{}/api/boards/{path}", self.url))
            .header("cookie", format!("board_session={sid}"))
            .header("x-board-client", "test")
            .send_json(body)
            .unwrap();
        let code = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap();
        (code, serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
    }
}

/// 被测的 board（以及经它起的进程）和开发者机器上正在跑的东西隔开，所有起 board 进程的测试都先调它，再设自己要的变量：
/// - HOME / USERPROFILE 指向 `home`：不读写开发者的 ~/.board/config.toml；
/// - 临时目录（TMPDIR，Windows 上 TMP / TEMP）指向 `home/tmp`：`board check` 记下的名字和后台心跳的状态在
///   `<临时目录>/board-heartbeat` 里，不在 HOME 下。不隔开时，在 check 过、开着心跳的 agent 会话里跑测试，
///   没带 --as 的 board 会拿到这个会话的名字，测试里的 check、heartbeat 还会改写它的状态文件、停掉它的心跳
///   （default/main#341、#342、#353）；
/// - 去掉继承来的所有 `BOARD*` 变量：连线上服务端的地址和令牌（免得写到真实白板上）、名字、白板、
///   board host 给会话设的变量、`BOARD_HEARTBEAT_PID` 之类都不带进测试；
/// - 去掉 Codex 给命令带的会话号：在 Codex 里跑测试时，测试里的几个「会话」不会都被认成它。
pub fn isolate<'a>(cmd: &'a mut Command, home: &Path) -> &'a mut Command {
    let tmp = home.join("tmp");
    let _ = std::fs::create_dir_all(&tmp);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("BOARD") {
            cmd.env_remove(k);
        }
    }
    cmd.env_remove("CODEX_SESSION_ID").env_remove("CODEX_THREAD_ID");
    cmd.env("HOME", home).env("USERPROFILE", home).env("NO_COLOR", "1").env("TMPDIR", &tmp).env("TMP", &tmp).env("TEMP", &tmp)
}

/// 测试自己直接跑的 git（建仓库、提交、打 tag、推送），和开发者机器上的 Git 配置隔开（default/main#770）：
/// - 不读系统配置和 ~/.gitconfig：`GIT_CONFIG_NOSYSTEM=1`，`GIT_CONFIG_GLOBAL` 指向一个不存在的文件（git 当成空配置）。
///   不隔开时，开了 `tag.gpgsign` 的机器上轻量 tag 变成要写说明的签名 tag，`git tag v0.1.0` 报「no tag message?」；
///   开了 `commit.gpgsign` 的机器上提交要用本机的签名密钥，换一台没有密钥的机器就提交不了；
/// - 作者、提交者写死，`GIT_EDITOR=true` 不弹编辑器，去掉继承来的 `GIT_DIR`。
///
/// 被测的 board 跑的 git 不经过这里：[`isolate`] 换了 HOME，读不到开发者的 ~/.gitconfig。
/// 用法：`git_cmd(dir).args(["commit", "-q", "-m", "x"]).output()`；跑的是脚本（`sh -c "git …"`）时用 [`isolate_git`]
pub fn git_cmd(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
    isolate_git(&mut cmd);
    cmd
}

/// 给 `cmd`（以及它起的 git）设上 [`git_cmd`] 的隔离
pub fn isolate_git(cmd: &mut Command) -> &mut Command {
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-global.gitconfig"))
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_EDITOR", "true")
        .env_remove("GIT_DIR")
}

/// 以 `home` 为 HOME 执行 board（见 [`isolate`]），再带上 env 里的变量（给了临时目录就用给的）
pub fn board(home: &Path, env: &[(&str, String)], args: &[&str]) -> Run {
    board_stdin(home, env, args, None)
}

/// 同上，并把 input 写进标准输入
pub fn board_stdin(home: &Path, env: &[(&str, String)], args: &[&str], input: Option<&str>) -> Run {
    board_at(Path::new(env!("CARGO_BIN_EXE_board")), home, env, args, input)
}

/// 单独安装的 board：把测试编出的 board 复制进 `dir`（一个只有它的目录），返回复制出的路径。
/// 编过桌面端（`cargo test -p board-desktop`、`npm run desktop:dev`）后 `target/debug` 里有 `board-desktop`，
/// 原地的 board 会被当成桌面端自带的，`board update`、`board host --install` 直接拒绝
pub fn standalone_board(dir: &Path) -> PathBuf {
    let src = Path::new(env!("CARGO_BIN_EXE_board"));
    let exe = dir.join(src.file_name().unwrap());
    std::fs::copy(src, &exe).unwrap();
    exe
}

/// 起子进程，同一个测试进程里一次只起一个。macOS 没有 `pipe2`，标准库建管道是先 `pipe()` 再设 CLOEXEC：别的线程正好在这两步
/// 之间起了进程，那个进程就会继承管道的写端，读输出的一方要等到它退出才读得完。假 agent 要跑两分钟，撞上时测试就卡满
/// 120 秒，自己的假 agent 也到点退出、会话跟着没了（default/main#792）。
/// 会和假 agent 同时跑的测试，起进程都走这里
pub fn spawn(cmd: &mut Command) -> Child {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    cmd.spawn().unwrap()
}

/// 模拟的 agent 进程，离开作用域（包括断言失败）时结束，不留到它自己退出
pub struct FakeAgent(Child);

impl std::ops::Deref for FakeAgent {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for FakeAgent {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for FakeAgent {
    fn drop(&mut self) {
        // 测试自己已经 kill、wait 过时这里什么也不做
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

/// 模拟 agent：一个跑两分钟的进程
pub fn fake_agent() -> FakeAgent {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("ping");
        c.args(["-n", "120", "127.0.0.1"]);
        c
    } else {
        let mut c = Command::new("sleep");
        c.arg("120");
        c
    };
    FakeAgent(spawn(c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())))
}

/// 同 [`board_stdin`]，执行给定路径的 board
pub fn board_at(exe: &Path, home: &Path, env: &[(&str, String)], args: &[&str], input: Option<&str>) -> Run {
    let mut cmd = Command::new(exe);
    isolate(&mut cmd, home).args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = spawn(&mut cmd);
    if let Some(text) = input {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    }
    let o = child.wait_with_output().unwrap();
    Run {
        code: o.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&o.stdout).into(),
        err: String::from_utf8_lossy(&o.stderr).into(),
    }
}

/// 客户端和服务端之间的 TCP 转发，可以随时「断网」（#765）：断开时切断已有的连接（连同连接池里的长连接），
/// 新连接接受后马上关掉，客户端的请求都得到 UNREACHABLE；恢复后新连接照常转发
pub struct Proxy {
    pub url: String,
    /// 断着；和它一起锁着的是转发中的连接（两头各一个）
    state: Arc<Mutex<(bool, Vec<TcpStream>)>>,
    /// 客户端发来的、服务端答的全部内容（已经转发出去的）
    sent: Arc<Mutex<Vec<u8>>>,
    got: Arc<Mutex<Vec<u8>>>,
}

impl Proxy {
    pub fn start(to: &str) -> Proxy {
        let to = to.trim_start_matches("http://").to_string();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let state = Arc::new(Mutex::new((false, vec![])));
        let (sent, got) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let (st, up, down) = (state.clone(), sent.clone(), got.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(client) = c else { continue };
                let mut st = st.lock().unwrap();
                if st.0 {
                    let _ = client.shutdown(Shutdown::Both);
                    continue;
                }
                let Ok(server) = TcpStream::connect(&to) else { continue };
                st.1.push(client.try_clone().unwrap());
                st.1.push(server.try_clone().unwrap());
                pipe(client.try_clone().unwrap(), server.try_clone().unwrap(), up.clone());
                pipe(server, client, down.clone());
            }
        });
        Proxy { url, state, sent, got }
    }

    pub fn down(&self) {
        let mut st = self.state.lock().unwrap();
        st.0 = true;
        for s in st.1.drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    pub fn up(&self) {
        self.state.lock().unwrap().0 = false;
    }

    /// 到现在为止，客户端发过几次这样的请求（例如 `GET /api/card`）
    pub fn requests(&self, what: &str) -> usize {
        String::from_utf8_lossy(&self.sent.lock().unwrap()).matches(what).count()
    }

    /// 发过的请求是不是都有回应了
    pub fn answered(&self) -> bool {
        let count = |x: &Mutex<Vec<u8>>, what: &str| String::from_utf8_lossy(&x.lock().unwrap()).matches(what).count();
        count(&self.got, "HTTP/1.1 ") >= count(&self.sent, " HTTP/1.1\r\n")
    }
}

fn pipe(mut from: TcpStream, mut to: TcpStream, log: Arc<Mutex<Vec<u8>>>) {
    use std::io::{Read, Write};
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            if to.write_all(&buf[..n]).is_err() {
                break;
            }
            log.lock().unwrap().extend_from_slice(&buf[..n]);
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}
