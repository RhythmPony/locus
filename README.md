# Locus

批量提取照片 EXIF，把带地理信息的照片转换为 Shapefile 或 File GDB 点要素，并按模板归档照片的命令行工具。

## 用法

```
locus -i input_directory -d output_directory -n layer_name [-m <archive_template>] [-a <copy|move|hardlink>] [--dry-run] [-r <y|n>] [-cs <coordinate_system>] [-e <extensions>] [-x <pattern>] [-o <y|n>] [-j <threads>]
locus --undo <journal_file>
```

| 参数 | 说明 |
| --- | --- |
| `-i` | 输入照片文件夹，必需 |
| `-d` | 输出文件夹，或以 `.gdb` 结尾的文件地理数据库路径，必需 |
| `-n` | 输出图层名，必需 |
| `-m` | 归档路径模板；不指定则不归档 |
| `-a` | 归档动作：`copy`（默认）、`move`、`hardlink`；须与 `-m` 一起使用 |
| `--dry-run` | 只预览，在当前目录生成 `<图层名>_<时间戳>_plan.csv` |
| `--undo` | 撤销一次运行，单独使用 |
| `-r` | 是否递归子文件夹，默认 `y` |
| `-cs` | 输出坐标系，默认 WGS84；可写 `WGS84`、`CGCS2000`、EPSG 代码、WKT 或 `.prj` 路径 |
| `-e` | 扩展名，逗号分隔；默认全部支持的格式 |
| `-x` | 排除的目录名、文件名或 glob；可重复，`-x ""` 清空 |
| `-o` | 同名图层已存在时是否覆盖：`y` 覆盖，`n` 默认不覆盖（在名称后加 `_1`、`_2`……） |
| `-j` | 读取、哈希、归档的线程数，默认 CPU 核数 |

- `?` 是唯一的帮助参数：`locus ?` 查看完整帮助，`locus ? -m -a` 只查看指定参数的详细说明。
- 双击或在终端中运行都进入交互模式，命令行参数视为输入的第一行。按回车开始执行，执行后按回车返回；输入 `?` 查看帮助，输入 `q` 退出。
- 带参数且标准输入不是终端时（管道、计划任务等）直接执行并返回退出码；批处理脚本中在命令末尾加 `< NUL` 即可。
- 支持格式：JPEG、TIFF、HEIC/HEIF、PNG、WebP、DNG、NEF、CR2、ARW。
- PowerShell 中逗号列表要加引号：`-e "jpg,heic"`。

示例：

```
locus -i D:/Photos -d D:/output -n Photos
locus -i D:/Photos -d D:/data.gdb -n Photos -cs CGCS2000
locus -i D:/Photos -d D:/data.gdb -n Photos -x backup -x "**/*_thumb.jpg"
locus -i D:/Photos -d D:/data.gdb -n Photos -m D:/Archive/[YEAR]/[MONTH]/
locus -i D:/Photos -d D:/data.gdb -n Photos -m D:/Archive/[DATE]_[HASH] -a move --dry-run
locus --undo D:/Photos_20261223_101500_journal.jsonl
```

## 归档模板

| 模板结尾 | 含义 | `IMG_1.jpg` 的结果 |
| --- | --- | --- |
| `arc/[YEAR]/` | 目录，保留原文件名 | `arc/2026/IMG_1.jpg` |
| `arc/[BASENAME]_[HASH].[EXT]` | 完整文件路径 | `arc/IMG_1_3fa9c21b.jpg` |
| `arc/[DATE]` | 文件基础名，自动加扩展名 | `arc/2026-11-23.jpg` |

| 变量 | 含义 |
| --- | --- |
| `[YEAR]` `[MONTH]` `[DAY]` `[DATE]` `[HOUR]` | 拍摄时间 |
| `[MAKE]` `[MODEL]` `[LENS]` | 厂商、机型、镜头 |
| `[GEO]` | `geo` 或 `nogeo` |
| `[PARENT]` | 原父文件夹名 |
| `[BASENAME]` `[EXT]` | 原文件名（不含扩展名）、原扩展名 |
| `[HASH]` | 文件内容哈希前 8 位 |

缺少取值的变量记为 `unknown`，字面量方括号写成 `[[` 和 `]]`，相对路径以当前目录为基准。

## 行为说明

- 归档时在控制台显示进度条，全部完成后才返回；输出重定向到文件时进度仍显示在控制台，不写入文件。设置环境变量 `LOCUS_PROGRESS=off` 可关闭。
- 归档从不覆盖已有文件：内容相同视为重复并跳过（`move` 时保留源文件），内容不同则整组追加 `_1`、`_2`。
- 只归档支持的格式。同目录同名的 DNG、NEF、CR2、ARW（须被 `-e` 选中）以及 XMP、AAE、MOV 随主照片一起归档；单独存在的附属文件和其他格式原位保留。
- 没有同名图片的 DNG、NEF、CR2、ARW 单独成点。
- 批次内内容相同的照片只归档一份、只生成一个点，其余在报告中标为 `duplicate`，源文件保持不动。
- 归档或写图层任一步失败、或按 Ctrl+C，本次改动全部回滚。进程被强行结束后，下次向同一输出位置运行时先回滚。
- `--undo` 保留运行后被修改过的文件和图层；被 `-o y` 覆盖的旧图层无法恢复。
- 写入已有 GDB 使用 GDAL 事务；写入期间不要在其他软件中编辑该库。进程被杀后下次运行按事务备份还原，并保留一份现场 `<名称>.gdb.locus-crash-*`。
- 扫描时自动排除输出目录和归档根目录。

## 输出

- 点要素默认 WGS 84，只包含带坐标的照片。
- 属性字段：`SRC_PATH`、`NEW_PATH`（归档时）、`FILE_NAME`、`TAKEN_AT`、`TZ_OFFSET`、`MAKE`、`MODEL`、`LENS`、`LNG`、`LAT`、`ALT`、`DIRECTION`、`FOCAL_MM`、`F_NUMBER`、`EXPOSURE`、`ISO`、`WIDTH`、`HEIGHT`。`LNG`、`LAT` 为原始 WGS 84 坐标。
- Shapefile 中超过 254 字节的路径续写到 `SRC_PATH2`、`NEW_PATH2` 等字段。
- 报告 `<图层名>_<时间戳>_report.csv` 和日志 `<图层名>_<时间戳>_journal.jsonl` 在输出文件夹中；GDB 输出时在 `.gdb` 的上一级目录。
- 退出码：`0` 成功；`1` 有个别文件出错或未能撤销；`2` 整体失败。

## 构建

本项目通过 vcpkg 动态链接 GDAL 等 C 库，所以要先下载并编译这些 C 库，再用 cargo 构建。需要 Rust 1.89 或更高版本。

### 1. 编译 C 库

打开 **Developer PowerShell for VS 2022**，进入项目根目录：

```powershell
vcpkg install --triplet x64-windows
```

完成后项目根目录下会生成 `vcpkg_installed/x64-windows/`。

### 2. 构建、测试

| 作用 | 命令 |
| --- | --- |
| 调试构建 | `cargo build` |
| 运行测试 | `cargo test --no-fail-fast` |
| 发行构建 | `cargo build --release` |

环境变量由 `.cargo/config.toml` 设置，`build.rs` 会把 DLL 和 PROJ 数据复制到程序旁边。

### 3. 发布

发布 `target/release/` 中的以下内容：

```
locus.exe
gdal.dll 等其他 DLL
share/
└── proj9/
```

> 注意：程序在 `locus.exe` 同级目录的 `share/proj9/proj.db` 查找该文件，找不到时改用环境变量 `PROJ_DATA` / `PROJ_LIB` 指向的目录。

## 授权许可

本项目采用 [MIT 许可证](https://opensource.org/license/mit)。

本项目依赖 GDAL、PROJ 等库，自行构建发布时，请同时保留这些库各自的版权和许可声明。

```
MIT License

Copyright (c) <year> <author>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
