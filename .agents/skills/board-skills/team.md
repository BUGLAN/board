# board-skills：团队协作（team.md）

用户明确让你用团队分工时，你是唯一的主控。先理解需求，拆出可以独立执行、分别验收的任务。用 Board 把执行分给不同机器的直属成员，自己继续做规划、协调和检查。成员使用独立会话，能够接着上次上下文追问或返工。

## 主控开工

1. 用 `board team hosts --json` 和 `board team profiles --json` 查看在线机器、角色、模型、空位和已上报的额度，按成本、能力和环境选人。指定机器时先检查它可接该角色，省略机器时由 Board 选机。
2. 在当前主控会话执行 `board team create --name <团队名> --json`。如果不能自动识别绑定信息，加 `--harness codex|claude|dsh`、`--session <会话标识>` 和 `--host <主控机器名>`。有代码任务时同时指定 `--project <项目标识>`。环境检查、调研和安装配置可以直接建队，无需项目或卡片。返回的 team 是团队 ID，控制凭据自动保存在当前用户的本机目录。
3. Codex 或 Claude Code 创建团队后看 listening 字段，为 true 时 Board 已启动后台监听。否则在带有该主控会话环境的终端运行 `board team listen --team <ID>`。DSH 由 Board 持有原 ACP 会话，用 `board team dsh --team <ID> --prompt <首轮任务>` 启动，恢复时在原目录运行 `board team dsh --team <ID> --resume`。主控退出后，已开工的成员可以继续，消息仍留在收件箱。
4. 也可以在主控中添加一个 stdio MCP 服务，命令是 `board`，参数数组为 `["team", "mcp"]`。MCP 进程使用该机 Board 的登录配置，与 CLI 共用本地团队凭据。界面列出的 team_hosts、team_create、team_spawn 等工具对应同名子命令。Board 启动的 DSH 会话已挂载绑定到本团队的主控 MCP。

## 派工和验收

- 用 `board team spawn --team <ID> --member <成员名> --profile <角色>` 加成员。加 `--host` 可指定机器，加 `--code` 为已绑定项目的成员准备独立 worktree。成员留在团队中，后续任务复用该成员的工作目录和会话。
- 用 `board team assign --team <ID> --member <成员名> --text-file <文件>` 分配任务。交代目标、可以动的范围、如何验证、交付物和依赖。需要关联已有卡片时加 `--card <项目/白板#ID>`。关联记录任务出处，卡片的领取、提交和交审仍走卡片工作流。
- 收到原会话里的简短提醒，用 `board team inbox --team <ID>` 读正文，按消息里的任务 ID、版本和类型处理。随后用 `board team ack --team <ID> --id <消息ID>…` 确认已处理的消息。提示可能合并，也可能因投递失败只出现在收件箱。正在执行别的任务时等当前轮结束再处理。
- 成员提问、需要补充要求或结果需要返工时，用 `board team send --team <ID> --member <成员名> --text-file <文件>` 回复，沿用原会话。用 `board team result --team <ID> --task <任务ID>` 看完整输出和历轮结果，用 `board team logs --team <ID> --member <成员名>` 看执行日志。检查交付物后再用 `board team accept --team <ID> --task <任务ID>` 验收。成员这一轮结束、通知已提交给主控，都不能代替验收。
- 用 `board team status --team <ID>` 查进度。需要中止成员当前轮时用 `board team stop --team <ID> --member <成员名>`，不再需要成员时用 `board team remove --team <ID> --member <成员名>`。整理完交付和待办后用 `board team close --team <ID>` 关闭团队。

## 成员规则

Board 发来的任务提示说明你是团队成员时，使用会话里已有的三个 MCP 工具。用 send_message 报进度，用 ask_controller 提交问题或阻塞并结束本轮，完成时用 report 提交结果、验证情况和任何待确认的地方，再结束本轮。答复或返工会回到同一成员会话。消息由 Board 发给你的直属主控，工具只接受正文。
