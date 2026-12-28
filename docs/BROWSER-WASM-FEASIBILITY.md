# SheetProof 浏览器 WASM 路线可行性评估与决策（X2-05）

> **最终决定：当前阶段「暂缓浏览器正式路线（Hold）」，不把浏览器原型宣称为正式支持。** 本机离线桌面应用与 CLI 仍是隐私敏感业务的首选交付形态。

## 1. 可复核实测：分块随机读取、核心对照与预算/取消控制

在 `crates/sheetproof-core/tests/wasm_feasibility.rs` 中，使用零操作系统文件句柄的 `ChunkedSliceReader`（4 KiB 块模拟 Web Worker + `FileReaderSync`/`Blob.slice` 分块随机读取）完成以下实测验证：

| 验证维度 | 实测方式 | 实际结果 |
|---|---|---|
| 小样本与核心对照 | `m0-02-source.xlsx` + `m3-05-exact.xlsx`（4 KiB 分块读取）对比原生 `Session::run` | 结论完全一致（`Decision::Clear`，退出码 `0`，人数与 150.30 元一致）；`m0-03-pivot-hidden.xlsx` 同样检出隐藏表与透视缓存残留（退出码 `3`） |
| 大样本预算超限受控 | 收紧 `work_bytes = 512` 模拟浏览器受限内存/工作量预算 | 立即受控停止返回 `Code::WorkLimit`，无崩溃、无通过误报 |
| 取消受控 | 通过共享 `Cancellation` 原子位取消分块读取 | 立即中止返回 `Code::Cancelled` |
| 零上传保证 | 全程纯内存字节流，无任何网络请求或外部主机交互 | 上传为 `0` |

## 2. WASM32 编译与浏览器运行时审计

| 评估维度 | 当前状态与实测发现 | 改造工作量 / 风险 |
|---|---|---|
| Rust 核心依赖兼容性 | `zip`（`deflate-flate2-zlib-rs` 纯 Rust）、`quick-xml`、`aho-corasick`、`unicode-normalization`、`serde`、`sha2` 均支持无 C 工具链编译 | 低（已在 X2-04 将 `sha2` 移至通用依赖） |
| 当前代码对 `wasm32-unknown-unknown` 的硬阻塞点 | (1) `ScanControl` 直接调用 `std::time::Instant::now()`（在 `wasm32-unknown-unknown` 上运行期 panic，需抽象单调时钟 trait）；(2) `getrandom 0.4` 需启用 `wasm_js` 后端；(3) 当前离线构建环境未安装 `wasm32-unknown-unknown` target | 中（需抽离时钟与随机数适配层，并增加 `wasm-bindgen` 桥接） |
| Web Worker 与同步取消 | 必须放入 Dedicated Web Worker 避免冻结主线程；若要支持扫描途中即时取消，`Atomics` + `SharedArrayBuffer` 强依赖服务端下发 `COOP`/`COEP` 响应头，纯本地 `file://` 双击 HTML 无法启用 `SharedArrayBuffer` | **高**（普通离线单页场景失去即时中断能力，只能强杀整个 Worker 并丢失状态） |
| 分块随机读取与峰值内存 | `FileReaderSync` + `Blob.slice` 可避免一次性把整份大文件读入 JS 堆，但 `wasm32` 线性内存上限（通常 1～2 GiB，移动端与部分浏览器标签页更低）仍须承载全唯一字段索引（本机 10 万行 `all_unique` 实测峰值 `187.04 MiB`，叠加 WASM 线性内存倍增策略与 JS 堆拷贝，大表易触发 OOM 崩溃） | **高**（大工作簿稳定性远不如原生 64 位进程） |
| 离线资源与供应链隔离 | 桌面端已内置 Noto Sans SC 可变字体（离线零外链）；浏览器版若作为静态页部署，需保证严格 CSP、完整离线 Service Worker 缓存且无法阻断用户浏览器内已安装的第三方扩展插件读取页面 DOM 或内存 | **高**（隐私隔离弱于受控离线桌面进程） |

## 3. 可支持原型边界与明确放弃条件

### 仅限后续可选研究原型的边界（绝非正式支持）
- 文件规模限制在 **≤ 10 MiB、≤ 10,000 行** 的中小工作簿；
- 仅用于离线内网托管（支持 `COOP`/`COEP` 与严格 `default-src 'self'` CSP）下的结构初筛；
- 明确提示「浏览器原型不支持大表与第三方扩展隔离，正式核验请使用离线桌面版或 CLI」。

### 明确放弃条件（触发任意一条即停止浏览器路线投入）
1. 目标业务需稳定核验 **50～100 MiB 或 10 万行级全唯一明细**（WASM32 线性内存与 Worker 拷贝开销难以在全浏览器一致达标）；
2. 部署环境无法提供 `COOP`/`COEP` 响应头（例如纯 `file://` 单页或受限静态托管），导致无法安全实现无损取消；
3. 机构安全基线要求阻断第三方浏览器扩展与浏览器历史/缓存侧信道（必须使用本机隔离原生桌面进程或 CLI）。

## 4. 结论
基于上述实测与风险权衡，**决定暂缓浏览器正式版本开发，保留核心 `Read + Seek` 流式无文件句柄能力与 `wasm_feasibility.rs` 回归测试，将正式产品交付重心保持在离线原生桌面端与 CLI/SDK。**
