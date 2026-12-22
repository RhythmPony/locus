# locus

批量提取照片（JPEG、TIFF、HEIC、PNG、WebP、DNG/NEF/CR2/ARW）的 EXIF：有坐标的写成 Shapefile 或 File GDB 点图层，并可按模板复制归档。

## 构建

```powershell
vcpkg install --triplet x64-windows
cargo build --release
```

发布时带上 `target/release/` 中的 `locus.exe`、`*.dll` 和 `share/`。

## 使用

```powershell
locus ?
locus -i D:/Photos -d D:/out.gdb -n photos
locus -i D:/Photos -d D:/shp -n photos -cs 32649 -x backup -x "**/*_thumb.jpg" -e "jpg,tif"
locus -i D:/Photos -d D:/out.gdb -n photos -m D:/Archive/[YEAR]_[MONTH]/[DAY]/[BASENAME]_[HASH].[EXT]
```

```powershell
locus -i D:/Photos -d D:/out.gdb -n photos -m D:/Archive/[YEAR]/[BASENAME].[EXT] -a move --dry-run
locus --undo D:/photos_journal.jsonl
```

## 交互模式

不带参数运行（或双击 exe）进入。逐行输入参数，后输入的覆盖先前的，`""` 恢复默认；`--dry-run` 切换开关；回车执行，`?` 帮助，`q` 退出。

## 行为说明

- `-e` 用逗号分隔（PowerShell 中加引号）；`-x` 可重复追加，`-x ""` 清空。
- `-m` 以 `/` 结尾为目录（保留原文件名）；以 `.[EXT]` 结尾为完整文件名；其他情况最后一段是基础名，自动加原扩展名。

- `-a copy|move|hardlink`，默认 copy。从不覆盖；内容相同视为重复并跳过（move 时保留源文件），内容不同则整组追加 `_1`、`_2`。
- 同目录同名的 RAW、XMP、AAE、MOV 与主文件（JPEG > HEIC > 其他图片）作为一组；没有同名图片的 DNG/NEF/CR2/ARW 单独成点。
- `--dry-run` 只在当前目录生成 `<图层名>_plan.csv`。
- 归档或写图层任一步失败、或按 Ctrl+C，本次改动全部回滚。断电或进程被杀后，下次向同一输出位置运行时先回滚。
- `--undo` 使用报告旁的 `<图层名>_journal.jsonl`；运行后被修改过的文件和图层会保留。被 `-o y` 覆盖的旧图层无法恢复。
- 写入已有 GDB 前会整库备份到 `<名称>.gdb.locus-bak`，请预留磁盘空间。
- 报告 `<图层名>_report.csv` 在输出文件夹中；GDB 输出时在 `.gdb` 的上一级。
- Shapefile 中超过 254 字节的路径续写到 `SRC_PATH2`、`NEW_PATH2` 等字段。
- 退出码：0 成功；1 有个别文件出错或未能撤销；2 整体失败。
