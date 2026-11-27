# 第三方组件与许可证

LeePanel-Docker 基于 LeePanel（MIT License，Copyright (c) 2026 LeePanel）修改。
原始 `LICENSE` 文件必须保留；根目录 `NOTICE` 说明了本项目是非官方修改版。

本文件列出主要第三方依赖及其许可证。**最终以 `Cargo.lock`、`package-lock.json`
以及镜像构建产出的 SBOM 为准。** 发布二进制/镜像时，应随附本文件与 `LICENSE`。

## Rust 依赖（主要）

| 组件 | 用途 | 许可证 |
|------|------|--------|
| tauri / tauri-plugin-* | 桌面壳（desktop feature，仅原桌面版） | Apache-2.0 OR MIT |
| russh | SSH 客户端 | Apache-2.0 |
| russh-keys | SSH 密钥处理 | Apache-2.0 |
| russh-sftp | SFTP 客户端 | Apache-2.0 |
| keyring | 系统钥匙串（desktop feature） | MIT OR Apache-2.0 |
| rusqlite | SQLite 绑定（bundled） | MIT |
| SQLite（bundled） | 嵌入式数据库 | Public Domain |
| tokio | 异步运行时 | MIT |
| serde / serde_json | 序列化 | MIT OR Apache-2.0 |
| base64 | 编码 | MIT OR Apache-2.0 |
| uuid | 会话/ID | MIT OR Apache-2.0 |
| dirs | 平台目录 | MIT OR Apache-2.0 |
| open | 打开外部程序（desktop） | MIT |
| log | 日志门面 | MIT OR Apache-2.0 |
| zeroize | 内存清理 | Apache-2.0 OR MIT |
| axum | Web 框架（Web 版） | MIT |
| tower / tower-http | HTTP 中间件（Web 版） | MIT |
| argon2 | 管理员口令哈希（Web 版） | MIT OR Apache-2.0 |
| chacha20poly1305 | 凭据加密（XChaCha20-Poly1305，Web 版） | MIT OR Apache-2.0 |
| rand / sha2 / hex / subtle | Web 加密与会话辅助 | MIT OR Apache-2.0 |

> 具体版本与完整依赖树：见 `src-tauri/Cargo.lock`。
> Tauri 相关依赖只在 `desktop` feature 下参与构建；Web 镜像不包含 GTK/WebKit。

## 前端依赖（主要）

| 组件 | 用途 | 许可证 |
|------|------|--------|
| React / React DOM | UI 框架 | MIT |
| TypeScript | 类型系统/编译 | Apache-2.0 |
| Vite | 构建工具 | MIT |
| Vitest | 单元测试 | MIT |
| i18next / react-i18next | 国际化 | MIT |
| @xterm/xterm | 终端 | MIT |
| @xterm/addon-fit / clipboard / web-links | xterm 插件 | MIT |
| qrcode | 2FA 二维码 | MIT |
| tweetnacl | 加密辅助 | Unlicense |
| @tauri-apps/api / plugins | 桌面 API（desktop 构建） | Apache-2.0 OR MIT |
| @tauri-apps/cli | 桌面构建工具（devDependency） | Apache-2.0 OR MIT |

> 具体版本：见 `package-lock.json`；可用 `npx license-checker --summary` 生成完整清单。

## 许可证义务摘要

- **MIT**：保留版权声明与许可文本；软件按“按现状”提供。
- **Apache-2.0**：保留版权/许可/ NOTICE（如有）；修改文件需说明；不得使用商标背书。
- **Unlicense**：公共领域，无署名义务（仍建议保留来源说明）。
- **Public Domain（SQLite）**：无义务。
- 本项目整体以 MIT 发布（见根目录 `LICENSE`）；第三方组件仍受各自许可证约束。

## 如何生成完整许可证清单

需要在有 Node.js / Rust 的环境执行：

```bash
# 前端
npx license-checker --summary
npx license-checker --json > docs/generated/npm-licenses.json

# Rust（示例，选择一个工具）
cargo install cargo-about
cargo about generate about.hbs > docs/generated/rust-licenses.html
# 或
cargo install cargo-license
cargo license --manifest-path src-tauri/Cargo.toml > docs/generated/rust-licenses.txt
```

镜像构建使用 buildx 的 `sbom: true`，会将 SBOM 附加到镜像（可用 `docker buildx imagetools
inspect` 查看）。发布前请：

1. 生成并人工抽查许可证清单；
2. 确认没有引入 GPL/AGPL 等与项目分发方式冲突的依赖；
3. 把关键第三方 NOTICE 文本随发行物提供；
4. 保留上游 LICENSE 与 NOTICE。

## 商标与名称

- “LeePanel” 指上游项目；本仓库使用 “LeePanel-Docker” 标识适配版。
- 本项目不声称获得原作者背书；不要移除/替换原项目的版权声明。
- 上游项目地址：https://github.com/gna1280072/LeePanel
