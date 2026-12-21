# viewrs 开发契约

[公共仓库](https://github.com/xiaosa305/viewrs) 使用 MIT 许可。Windows 优先，核心保持跨平台。

## 开始前

- 按 [路线图](docs/ROADMAP.md) 一次只做一个获准任务。先核对分支、工作区、子模块、入口、依赖和影响范围，明确疑点、取舍和可验收结果。
- 以 [产品范围](docs/PRD.md)、[架构](docs/ARCHITECTURE.md) 和 [审计规则](docs/AUDIT_RULES.md) 为准。遵守全部 P0 红线，保留他人已有工作，不做无关修改。
- 使用 Rust 2024，MSRV 和 CI 均为 1.100.1，主目标为 `x86_64-pc-windows-msvc`。P1-T0 临时允许本地 GNU 验证，后续任务恢复 MSVC。
- 在根清单统一版本和 lint，成员继承。桌面程序须跟踪 `Cargo.lock`。文本采用 UTF-8 无 BOM、LF，文件末尾保留一个换行，批处理文件使用 CRLF。

## 交付门禁

在仓库根目录依次运行，全部通过且无警告。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check --workspace --all-targets
```

根据任务补充运行验证。CI 在面向 main 的 PR 和 main 推送时运行格式、Clippy 与锁定依赖的测试，推送时额外验证 release 构建。

实施和独立审查由不同人员或代理负责。交付报告列出改动文件、锁定版本、实际检查结果、未验证项和遗留风险。交付后停止，等待外部架构师 Antigravity 审查通过并获下一任务授权。提交、推送和修改 main 历史均需明确授权。
