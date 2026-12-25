# mitdx

通达信 (TDX) 市场数据接口，Rust 核心 + Python 封装。

[![PyPI](https://img.shields.io/pypi/v/mitdx.svg)](https://pypi.org/project/mitdx/)
[![Python](https://img.shields.io/pypi/pyversions/mitdx.svg)](https://pypi.org/project/mitdx/)
[![License: MITNC-1.0](https://img.shields.io/badge/license-MITNC--1.0-254cc4)](./LICENSE)
[![Quality Gate Status](https://sonarcloud.io/api/project_badges/measure?project=Michaol_mitdx&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=Michaol_mitdx)

## 支持的 TDX 协议

| 协议                        | 指令      | 功能                | Python API          |
| --------------------------- | --------- | ------------------- | ------------------- |
| `get_security_count`        | `0x044E`  | 市场证券数量        | `stock_count()`     |
| `get_security_list`         | `0x0450`  | 证券列表 (代码/名称)| `stocks()` `stock_all()` |
| `get_security_bars`         | `0x052D`  | K 线数据            | `bars()` `minute()` |
| `get_index_bars`            | `0x052D`  | 指数K线 (含涨跌家数)| `index_bars()`      |
| `get_security_quotes`       | `0x5053E` | 实时五档盘口        | `quotes()`          |
| `get_transaction_data`      | `0x0FC5`  | 当日分笔成交        | `transactions()`    |
| `get_minute_time_data`      | `0x051D`  | 当日分时数据        | `minute_data()`     |
| `get_history_minute_time`   | `0x0FB4`  | 历史分时数据        | `history_minute_data()` |
| `get_history_transaction`   | `0x0FB5`  | 历史分笔成交        | `history_transactions()` |
| `get_xdxr_info`             | `0x000F`  | 除权除息            | `xdxr()`            |
| `get_finance_info`          | `0x0010`  | 财务摘要            | `finance()`         |
| `get_company_info_category` | `0x02CF`  | F10 公司资料目录    | `f10()`             |
| `get_company_info_content`  | `0x02D0`  | F10 公司资料内容    | `f10()`             |
| `get_block_info_meta`       | `0x02C5`  | 板块元数据          | `block_meta()`      |
| `get_block_info`            | `0x06B9`  | 板块成分股          | `block_info()`      |
| `get_report_file`           | `0x06B9`  | 报表文件下载        | —                   |

## Changelog

### v1.1.14 (2026-12-25)

全接口数据准确性交叉审计修复（BUG-01 ~ BUG-07，详见 [docs/BUGS.md](./docs/BUGS.md)）：

- **`minute_data()` 当日分时（BUG-01）**：跳过现网通达信 `0x051d` 响应中嵌入的变长 3 档盘口摘要头（兼容旧格式与截断保护），修复价格漂移与负成交量。
- **`stocks()` / `stock_all()`（BUG-02）**：`pre_close` 改按标准 IEEE-754 小端 `f32` 解码（不再使用 `get_volume()`），消除昨收错乱与 `5.87e-39`。
- **自适应价格除数（BUG-03）**：新增 `price_decimal_point` / `quote_price_divisor` / `tick_price_divisor`，覆盖 `quotes()`、`minute_data()`、`history_minute_data()`、`transactions()`、`history_transactions()`，修复 ETF/LOF/沪市 B 股（3 位小数）与可转债/国债/回购（4 位小数，分笔 `/1000`）价格放大 10×/100× 的问题。
- **`finance()` 财务摘要（BUG-04）**：金额字段由 `* 10000.0` 修正为 `* 1000.0`（千元 → 元），修正继承自 `pytdx` 的 10× 放大问题；股本字段保留 `* 10000.0`（万股 → 股），并标注 4 个已被现网复用的历史股改槽位（`guojiagu`/`faqirenfarengu`/`farengu`/`zhigonggu`）。
- **`f10()` 公司资料（BUG-05）**：`get_company_info_content` 改为按 `20,000 B` 分块拉取（上限 `256` 轮），拼接完整原始字节后统一执行一次 GBK 解码，修复超 `30,720 B` 栏目被静默截断及潜在跨块乱码。
- **`Reader.daily()` 离线日线（BUG-06）**：`SH_BOND`/`SZ_BOND` 调整为 `[0.0001, 0.01]`，`SH_FUND` 调整为 `[0.001, 0.01]`，并补充 `SH_MAP` 中的 `"52"`/`"56"` 前缀。
- **`Affair.parse()` 财务包解析（BUG-07）**：兼容官方早期 20 字节纯头部空财报包（`max_count == 0` 且 `report_size == 0xFFFFFFFC`，如 `gpcw19881231.zip`），正常返回空表。

<details>
<summary>历史版本</summary>

### v1.1.13 (2026-12-25)

通达信实盘连接修复、全面代码审查闭环、仓库瘦身与模块重构：

- **连接修复**：移除被官方主站拒绝的旧版 `SETUP_CMD3` 握手包（此前导致 `客户端与行情主站不匹配,不能使用!` 空载荷）；依据官方客户端 `connect.cfg` 更新 12 个跨地域 `HQ_HOSTS` 与 `GP_HOSTS`。
- **数据正确性**：
  - 修复 `Quotes.block_info()` 分块重叠数据损坏（改按分块大小请求并按实际长度推进，MD5 校验一致，补充字节/轮次上限）。
  - 修复 `Affair._to_df(..., backend='polars')` 列名左移错位及 581 列全宽财报 9 组重复列名 `DuplicateError`。
  - 修复 `Quotes._market_code()` / `_index_market_code()` 显式 `sh`/`sz` 前缀丢失，补齐沪市 `110`/`113`/`132`/`204` 债券/逆回购前缀；`finance()` 空响应返回 `(0, 0)`。
  - `Reader` 支持北交所显式 `bj` 前缀、`92xxxx` 股票及 `89xxxx` 北证指数（`BJ_INDEX`）。
- **安全与并发**：
  - `Affair` 改用 `zipfile.ZipFile` 安全流式解压（路径穿越拦截 + 声明/实际双上限）防 Zip Bomb；股票代码解码去 `\x00` 容错。
  - `Calendar` 新增 `_HOLIDAY_LOCK` 双重检查锁、2 MiB 响应上限、GBK `errors='replace'`、临时文件原子写缓存及动态版本号 `User-Agent`。
  - `Quotes` 抽取 `_rpc_guard()` 统一异常断连，`connect()` 重连前清理旧连接，`f10()` 支持可选 `categories` 过滤，未知 `**kwargs` 发出 `UserWarning`。
- **Rust 核心与工程瘦身**：
  - `TdxClient::send_and_recv()` 异常自动清空 `self.stream`；将 `src/network.rs` 拆分为 `src/network/{mod,bars,market,tests}.rs` 并统一 `parse_u16_le`/`parse_u32_le`/`parse_f32_le`；`get_security_quotes([])` 未连接时直接返回空列表。
  - `src/reader.rs` 移除 `memmap2`（全 crate `unsafe` 归零），改用 `std::fs::read` + `py.detach()` 释放 GIL 离线解析。
  - 移除未使用依赖 `bytemuck` 与 `memmap2`；`Cargo.toml` 声明 `rust-version = "1.88"`；移除 Git 跟踪的旧版 `v1.0.0` `release/` 构建产物（-8.22 MB）；CI 补充 `cargo clippy`、`cargo test --lib`（含 `LD_LIBRARY_PATH`）与 `ruff`。

### v1.1.12 (2026-11-14)

SonarCloud 质量门禁闭环（新代码安全评级 + 重复率两项 ERROR 清零）：

- `network.rs` 协议解析提取共享助手：bars/index_bars 请求构造与价格计算、minute/history-minute 解析循环、分笔记录前缀——消除新代码重复块（门禁 4.6% → 达标），请求包字节级不变。
- `affair`：文件名验证后追加 `os.path.basename` 归一化，使净化点对污点分析可见（S8707）；`downdir` 为用户自选目录的设计意图流，按 FALSE_POSITIVE 审查关闭。
- `quotes`：切片比较改 `startswith`（S6659）；`Union` → `|` 类型语法（S6546，`__future__` annotations 保持 Python 3.9 兼容）。

### v1.1.11 (2026-11-14)

代码审查全量修复（24 项发现 + 终审 9 项 + Sonar 反馈），离线测试 262 + Rust 单元测试 35 全部通过。

**关键修复**

- Reader 市场推断对齐 mootdx 规则链：000xxx/002xxx 等深市代码不再误读沪市指数文件；补齐 132/204/7x/bj 前缀、默认市场与大小写归一化。
- 带前缀 symbol（`sh600036`/`SH600036`）统一剥离并小写化后再发送，杜绝静默查错证券。

**协议与并发 (Rust)**

- 全部阻塞网络 I/O 释放 GIL（`py.detach`），不再冻结其他 Python 线程。
- 握手响应改用 `read_exact`，消除 TCP 分段导致的响应流错位；握手失败显式报错。
- `get_price` 移位溢出防护 + 截断守卫：畸形包不再 panic 或产生全零垃圾记录。
- `quotes` 包长溢出显式报错（不再静默 u16 截断）；Python 侧按 80 只分批。
- 支持域名连接（`ToSocketAddrs`）与 `TCP_NODELAY`；ping 时延不再计入 DNS 时间。
- `finance()` 补齐 `baoliu2` 字段（35 字段，与 pytdx 实盘差分零偏差）。

**健壮性 (Python)**

- `k()` 分页回溯历史（82 批 × 800 根，受 u16 start 协议上限约束）；日期校验前置于连接。
- `affair`：异常路径断连；服务器文件名路径穿越拦截；下载 512MiB/10 万轮上限；.dat 头部与聚合单元数校验。
- `calendar`：节假日数据缺失不再永久缓存空集合，60s 冷却重试。
- 用户输入错误不再触发断连重连；`quotes([])` 零网络立即返回。

**文档与工程**

- 修正 frequency 表（5=周线 6=月线 7/8=1分钟 10=季线 11=年线）。
- 补充 MIT LICENSE；CI release 权限收紧（仅 id-token）；版本号三处统一。
- Sonar S3776/S8513/S125/S6546 清零；9 个 S1313 hotspot 审查为 SAFE（公开行情服务器地址）。
- `test_calendar` 标记 `network`；README 开发指引改为 `pytest -m "not network"`。

### v1.1.10 (2026-05-26)

安全修复：添加 `uv.lock` 锁定 Python 依赖版本（25 个包），解决依赖版本不可预测的安全警告。

### v1.1.9 (2026-05-26)

新增 7 个通达信标准 HQ 协议接口，补齐分时数据、历史数据、指数K线和板块数据能力。

| 新增协议                    | 指令     | 功能                                |
| --------------------------- | -------- | ----------------------------------- |
| `get_index_bars`            | `0x052D` | 指数K线 (含涨跌家数 up/down_count)  |
| `get_minute_time_data`      | `0x051D` | 当日分时数据                        |
| `get_history_minute_time`   | `0x0FB4` | 历史分时数据 (指定日期)             |
| `get_history_transaction`   | `0x0FB5` | 历史分笔成交 (指定日期)             |
| `get_block_info_meta`       | `0x02C5` | 板块元数据 (文件尺寸/哈希)          |
| `get_block_info`            | `0x06B9` | 板块成分股数据                      |

新增 Python API：`index_bars()` · `minute_data()` · `history_minute_data()` · `history_transactions()` · `block_meta()` · `block_info()` · `k()`

其他：`index()` 现为 `index_bars()` 别名，自动识别指数市场码 (000xxx/88xxxx/99xxxx→SH，399xxx→SZ)；新增 `_parse_block_data()` Python 板块文件解析器；`k()` 支持日期范围 K 线查询。

**v1.1.8 (2026-05-25)**

新增 TDX 协议 `GetSecurityCount` / `GetSecurityList` 命令，支持从通达信服务器获取全量股票代码与名称映射。

| 新增协议              | 指令     | 功能                                |
| --------------------- | -------- | ----------------------------------- |
| `get_security_count`  | `0x044E` | 获取市场证券数量                    |
| `get_security_list`   | `0x0450` | 获取证券列表 (代码/名称/昨收等)     |

新增 Python API：`stock_count()` · `stocks()` · `stock_all()`

其他：Rust 层新增 `parse_u16_le()` / `parse_u32_le()` 辅助函数消除重复；Python 层新增 `MARKET_SH` / `MARKET_SZ` / `SECURITY_LIST_BATCH_SIZE` 常量；`stock_all()` 与 `stocks()` 分页逻辑去重；全量 `logger.exception()` 替换 `logger.error()` 保留堆栈跟踪；市场参数校验与 mootdx API 兼容。

**v1.1.7 (2026-04-30)**

修复 1.1.4/1.1.5 严重核心回归：重构后 `get_security_bars`、`get_company_info_category`、`get_transaction_data` 结构化请求时由包头数据长度与实际写入长度不匹配阻碍服务端响应导致的 EAGAIN Socket 超时挂起，现已将被强转为 `u8` 的 `market` 字段在底层通信层恢复回原生的 `u16` 二字节结构，对齐发包长度完美解决。
同步彻底修复 MacOS (aarch64) 版本 CI 构建时由于跨缓存损坏引起的 `sccache` 序列化警告反序列化报错（已在 Actions 环境静默绕过并配置禁用 sccache）。

**v1.1.4 (2026-04-30)**

代码审查全量修复：Rust 协议层 market 参数统一为 `u8` 并修正 `get_transaction_data` 数据包长度；修复 `reader.rs` 分钟线日期解码与 `protocol.rs` 不一致；`affair.py` 文件句柄泄漏修复；`calendar.py` 网络失败增加日志警告；所有网络测试标记 `@pytest.mark.network`，CI 增加 test job。

**v1.1.3 (2026-04-30)**

修复 SonarCloud 安全审查项：测试文件移除硬编码 IP（改为引用 `consts.py`）；CI 收紧 tag 触发规则和权限声明。

**v1.1.2 (2026-04-30)**

文档修正，与 PyPI 同步。

**v1.1.1 (2026-04-30)**

修复 `finance()` 语义错误：改为调用独立的 `get_finance_info`（CMD `0x0010`），返回 34 字段财务摘要。

**v1.1.0 (2026-04-30)**

新增 5 个 Rust 原生协议解析器，Python 层对齐全部 mootdx 核心 API。

| 新增协议                    | 指令      | 功能                        |
| --------------------------- | --------- | --------------------------- |
| `get_xdxr_info`             | `0x000F`  | 除权除息                    |
| `get_transaction_data`      | `0x0FC5`  | 分笔成交                    |
| `get_security_quotes`       | `0x5053E` | 实时五档盘口                |
| `get_company_info_category` | `0x02CF`  | F10 公司资料目录            |
| `get_company_info_content`  | `0x02D0`  | F10 公司资料内容 (GBK→UTF8) |

新增 Python API：`xdxr()` · `transactions()` · `quotes()` · `finance()` · `f10()` · `minute()` · `index()`

其他：新增 `encoding_rs` 依赖处理 GBK；统一使用 `read_response()` / `require_stream()` 消除重复代码；`_market_code()` 改用 `removeprefix()` 替代 `lstrip()`。

**v1.0.0 (2026-04-29)**

首个正式版本。Rust 核心实现 K 线解析、VIPDOC 文件读取、TDX HQ 协议。Python 层提供 Reader / Quotes / Affair / Calendar 四个模块，CLI 工具，Pandas / Polars 双后端，CI/CD 跨平台 Wheel 构建。

</details>

## 安装

PyPI（发布后可用）：

```bash
pip install mitdx
```

从 GitHub Release 安装预编译 Wheel：

```bash
pip install mitdx --find-links https://github.com/Michaol/mitdx/releases/latest
```

从源码构建：

```bash
pip install maturin
git clone https://github.com/Michaol/mitdx.git && cd mitdx
maturin develop --release
```

## 用法

### Reader — 离线 VIPDOC 文件读取

```python
from mitdx.reader import Reader

reader = Reader.factory(market='std', tdxdir='C:/new_tdx')

df = reader.daily(symbol='600036')
df = reader.minute(symbol='600036', suffix=1)   # 1分钟线
df = reader.fzline(symbol='600036')              # 5分钟线
```

`symbol` 支持纯代码 (`600036`) 或带前缀 (`sh600036`)，自动推断交易所。返回值为 Pandas `DataFrame`（`Quotes` 与 `Affair` 支持 `backend='polars'`）。

### Quotes — 实时行情

```python
from mitdx.quotes import Quotes
from mitdx.consts import MARKET_SH, MARKET_SZ

with Quotes.factory(market='std') as q:
    # 证券列表
    count = q.stock_count(market=MARKET_SH)                     # 市场证券数量
    df = q.stocks(market=MARKET_SH)                              # 单市场证券列表 (自动分页)
    df = q.stock_all()                                           # 沪深全量证券列表

    # 行情数据
    df = q.bars(symbol='600036', frequency=9, count=20)          # K线
    df = q.minute(symbol='600036', frequency=0, count=20)        # 分钟线 (bars 别名)
    df = q.index_bars(symbol='000001', frequency=9, count=20)    # 指数K线 (含涨跌家数)
    df = q.xdxr(symbol='600036')                                 # 除权除息
    df = q.transactions(symbol='600036', start=0, count=30)      # 当日分笔成交
    df = q.quotes(symbols=['600036', '000001'])                  # 实时快照 (批量)
    df = q.finance(symbol='600036')                              # 财务数据
    info = q.f10(symbol='600036')                                # F10 公司资料

    # 分时与历史数据
    df = q.minute_data(symbol='600036')                          # 当日分时数据
    df = q.history_minute_data(symbol='600036', date=20250520)   # 历史分时数据
    df = q.history_transactions(symbol='600036', date=20250520)  # 历史分笔成交

    # 板块数据
    meta = q.block_meta('block_zs.dat')                          # 板块元数据
    df = q.block_info('block_zs.dat')                            # 板块成分股

    # 日期范围K线
    df = q.k(symbol='600036', begin='20250501', end='20250520')  # 按日期范围查K线
```

手动指定服务器：

```python
q = Quotes(market='std')
q.connect(ip='110.41.147.114', port=7709)
df = q.bars(symbol='600036', frequency=9, start=0, count=100)
q.disconnect()
```

所有方法均支持 `backend='polars'` 参数切换至 Polars DataFrame。

**`stocks()` / `stock_all()` 返回字段：**

| 字段            | 类型   | 说明                                |
| --------------- | ------ | ----------------------------------- |
| `code`          | str    | 证券代码 (如 `600036`)              |
| `name`          | str    | 证券名称 (GBK→UTF-8)               |
| `volunit`       | int    | 最小交易单位 (通常 100)             |
| `decimal_point` | int    | 价格小数位数 (通常 2)               |
| `pre_close`     | float  | 昨收价                              |
| `market`        | int    | 市场代码 (仅 `stock_all()` 返回)    |

**`frequency` 参数：**

| 值   | 含义   | 值      | 含义            |
| ---- | ------ | ------- | --------------- |
| `0`  | 5分钟  | `5`     | 周线            |
| `1`  | 15分钟 | `6`     | 月线            |
| `2`  | 30分钟 | `7`     | 1分钟           |
| `3`  | 1小时  | `8`     | 1分钟           |
| `4`  | 日线   | **`9`** | **日线 (默认)** |
| `10` | 季线   | `11`    | 年线            |

### Affair — 财务数据

```python
from mitdx.affair import Affair

files = Affair.files()                                                          # 文件列表
Affair.fetch(downdir='./data', filename='gpcw20240331.zip')                     # 下载
df = Affair.parse(downdir='./data', filename='gpcw20240331.zip')                # 解析
```

### Calendar — 交易日历

```python
import datetime
from mitdx.calendar import is_trading_day, is_holiday

is_trading_day()                        # 今天是否交易日
is_holiday(datetime.date(2026, 1, 1))   # 指定日期是否假日
```

### CLI

```bash
mitdx quotes --symbol 600036 --count 10 --backend polars
mitdx affair list
mitdx affair fetch --filename gpcw.txt
mitdx reader daily --symbol 600036 --tdxdir C:/new_tdx
```

### Rust 底层接口

```python
from mitdx._core import read_daily_bars, read_minute_bars, TdxClient

records = read_daily_bars('path/to/sh600036.day', price_coeff=0.01, vol_coeff=0.01)
records = read_minute_bars('path/to/sh600036.lc1')

client = TdxClient()
client.connect('110.41.147.114', 7709)
bars = client.get_security_bars(category=9, market=1, code='600036', start=0, count=10)
count = client.get_security_count(market=1)
stocks = client.get_security_list(market=1, start=0)
index = client.get_index_bars(category=9, market=1, code='000001', start=0, count=10)
minute = client.get_minute_time_data(market=1, code='600036')
hist_min = client.get_history_minute_time_data(market=1, code='600036', date=20250520)
hist_tx = client.get_history_transaction_data(market=1, code='600036', start=0, count=10, date=20250520)
meta = client.get_block_info_meta(block_file='block_zs.dat')
chunk = client.get_block_info(block_file='block_zs.dat', start=0, size=meta['size'])
client.disconnect()
```

## 项目结构

```
mitdx/
├── src/                     # Rust (PyO3)
│   ├── lib.rs               # 模块入口
│   ├── reader.rs            # VIPDOC 解析
│   ├── network/             # TDX HQ 协议客户端 (mod/bars/market/tests)
│   ├── protocol.rs          # 变长价格编码 / 浮点解码
│   └── server.rs            # 并发 ping
├── python/mitdx/            # Python
│   ├── quotes.py            # 实时行情
│   ├── reader.py            # 离线数据
│   ├── affair.py            # 财务数据
│   ├── calendar.py          # 交易日历
│   ├── cli.py               # 命令行工具
│   ├── consts.py            # 服务器地址 / 常量
│   ├── columns.py           # 财报列名 (580+)
│   ├── utils.py             # DataFrame 转换
│   └── _core.pyi            # Rust 扩展类型标注
├── Cargo.toml
└── pyproject.toml
```

## 开发

需要 Python ≥ 3.9、Rust ≥ 1.88、Maturin ≥ 1.12。

```bash
python -m venv .venv && .venv\Scripts\activate
pip install maturin pytest pandas polars
maturin develop --release
pytest -m "not network" -v   # 离线测试；联网测试需显式 -m network
```

## 从 mootdx 迁移

| mootdx                                       | mitdx                                     | 变化                            |
| -------------------------------------------- | ----------------------------------------- | ------------------------------- |
| `from mootdx.reader import Reader`           | `from mitdx.reader import Reader`         | 包名                            |
| `Reader.factory(market='std', tdxdir=...)`   | 相同                                      | —                               |
| `reader.daily(symbol='600036')`              | 相同                                      | —                               |
| `Quotes.factory(market='std')`               | 相同                                      | —                               |
| `q.bars(symbol=..., offset=10)`              | `q.bars(symbol=..., count=10)`            | `offset` → `count`              |
| `q.stock_count(market=MARKET_SH)`            | 相同                                      | —                               |
| `q.stocks(market=MARKET_SH)`                 | 相同                                      | —                               |
| `q.stock_all()`                              | 相同                                      | —                               |
| `q.index_bars(symbol='000001')`              | 相同                                      | —                               |
| `q.minute_data(symbol='600036')`             | `q.minute_data(symbol='600036')`          | —                               |
| `q.minutes(symbol, date='20250520')`         | `q.history_minute_data(symbol, date=20250520)` | 方法名                    |
| `q.transactions(symbol, date='20250520')`    | `q.history_transactions(symbol, date=20250520)` | 方法名                 |
| `q.block('block_zs.dat')`                    | `q.block_info('block_zs.dat')`            | 方法名                          |
| `from mootdx.consts import MARKET_SH`        | `from mitdx.consts import MARKET_SH`      | 包名                            |

## License

[MITNC-1.0](LICENSE)
