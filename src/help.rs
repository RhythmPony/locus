// 帮助文本：用法行、完整帮助、单项帮助都从同一张选项表生成

struct OptSpec {
    short: &'static str,      // 参数名
    value_name: &'static str, // 取值占位名；开关参数为空
    required: bool,
    summary: &'static str, // 完整帮助里的一行说明
    detail: &'static str,  // 单项帮助里的详细说明（每行已带缩进）
}

const OPTIONS: [OptSpec; 13] = [
    OptSpec {
        short: "-i",
        value_name: "input_directory",
        required: true,
        summary: "输入照片文件夹",
        detail: "  输入照片所在的文件夹。同名的受支持 RAW 和 XMP、AAE、MOV 随照片一起归档。\n  内容相同的照片只处理一份。",
    },
    OptSpec {
        short: "-d",
        value_name: "output_directory",
        required: true,
        summary: "输出文件夹或 .gdb 文件地理数据库路径",
        detail: "  普通文件夹输出 Shapefile；以 .gdb 结尾则创建或写入 File Geodatabase。\n  报告和操作日志放在该文件夹，对于文件地理数据库则放在 .gdb 的上一级目录。",
    },
    OptSpec {
        short: "-n",
        value_name: "layer_name",
        required: true,
        summary: "输出图层名称",
        detail: "  Shapefile 或 GDB 图层名。不能为空，不能包含 \\ / : * ? \" < > | 和点。",
    },
    OptSpec {
        short: "-m",
        value_name: "archive_template",
        required: false,
        summary: "归档路径模板；不指定则不归档",
        detail: "  以 / 结尾：表示目录，保留原文件名。\n  以 .[EXT] 结尾：表示完整文件路径。\n  其他情况：最后一段是文件基础名，自动加原扩展名。\n  变量：[YEAR] [MONTH] [DAY] [DATE] [HOUR] [MAKE] [MODEL] [LENS]\n        [GEO] [PARENT] [BASENAME] [HASH] [EXT]\n  缺少取值的变量记为 unknown；字面量方括号写成 [[ 和 ]]。",
    },
    OptSpec {
        short: "-a",
        value_name: "copy|move|hardlink",
        required: false,
        summary: "归档动作，默认 copy；须与 -m 一起使用",
        detail: "  copy：复制，原照片不动（默认）。\n  move：移动；内容重复的照片保留在原处。\n  hardlink：硬链接，只能在同一磁盘卷内（需要 NTFS 等支持硬链接的文件系统）。\n  任何动作都不覆盖已有文件：内容相同则跳过，内容不同则整组追加 _1、_2 ……",
    },
    OptSpec {
        short: "--dry-run",
        value_name: "",
        required: false,
        summary: "只预览，生成计划文件",
        detail: "  不复制、不移动、不写图层，只在当前目录生成计划文件 <图层名>_<时间戳>_plan.csv。",
    },
    OptSpec {
        short: "--undo",
        value_name: "journal_file",
        required: false,
        summary: "撤销一次运行（单独使用）",
        detail: "  日志为报告旁边的 <图层名>_<时间戳>_journal.jsonl。\n  运行后被修改过的文件和图层保留不动；被 -o y 覆盖掉的旧图层无法恢复。",
    },
    OptSpec {
        short: "-r",
        value_name: "y|n",
        required: false,
        summary: "是否递归子文件夹，默认 y",
        detail: "  y：处理所有子文件夹（默认）。\n  n：只处理输入文件夹本层。",
    },
    OptSpec {
        short: "-cs",
        value_name: "coordinate_system",
        required: false,
        summary: "输出坐标系，默认 WGS84（EPSG:4326）",
        detail: "  可写 WGS84、CGCS2000、EPSG:4490、4490、WKT 文本，或 .prj 文件路径。\n  照片坐标按 WGS 84 读取，与输出坐标系不同时自动转换。",
    },
    OptSpec {
        short: "-e",
        value_name: "extensions",
        required: false,
        summary: "扩展名，逗号分隔；默认全部支持的格式",
        detail: "  支持 jpg、jpeg、tif、tiff、heic、heif、png、webp、dng、nef、cr2、arw，不区分大小写。\n  PowerShell 中要加引号，如 -e \"jpg,heic\"。",
    },
    OptSpec {
        short: "-x",
        value_name: "pattern",
        required: false,
        summary: "排除的目录名、文件名或 glob，可重复",
        detail: "  匹配名称或相对输入文件夹的路径，不区分大小写；* 不跨目录，** 跨目录。\n  可重复追加；-x \"\" 清空之前的全部排除项。",
    },
    OptSpec {
        short: "-o",
        value_name: "y|n",
        required: false,
        summary: "是否覆盖同名图层，默认 n",
        detail: "  y：覆盖同名图层。\n  默认不覆盖；在图层名称后依次追加 _1、_2 ……\n  只影响图层，归档文件从不覆盖。",
    },
    OptSpec {
        short: "-j",
        value_name: "threads",
        required: false,
        summary: "线程数，默认 CPU 核数",
        detail: "  正整数。用于读取 EXIF、计算哈希和归档。",
    },
];

fn left(o: &OptSpec) -> String {
    if o.value_name.is_empty() { o.short.into() } else { format!("{} <{}>", o.short, o.value_name) }
}

pub fn usage_line() -> String {
    let mut s = String::from("用法：locus");
    for o in OPTIONS.iter().filter(|o| o.short != "--undo") {
        if o.required {
            s += &format!(" {} {}", o.short, o.value_name);
        } else {
            s += &format!(" [{}]", left(o));
        }
    }
    s
}

pub fn help_text() -> String {
    let width = OPTIONS.iter().map(|o| left(o).len()).max().unwrap_or(0) + 4;
    let line = |name: &str, summary: &str| format!("{:<width$}{summary}\n", format!("  {name}"));
    let mut s = format!("Locus - Photo EXIF to GIS Points and Archiver\n\n{}\n      locus --undo <journal_file>\n", usage_line());
    for (title, required) in [("必需参数", true), ("可选参数", false)] {
        s += &format!("\n{title}：\n");
        for o in OPTIONS.iter().filter(|o| o.required == required) {
            s += &line(&left(o), o.summary);
        }
    }
    s += &line("?", "显示帮助；必须是第一个参数。后面可跟若干参数名，只显示这些参数的详细说明");
    s += r#"
示例：
  locus -i D:/Photos -d D:/output -n Photos
  locus -i D:/Photos -d D:/data.gdb -n Photos -cs CGCS2000
  locus -i D:/Photos -d D:/data.gdb -n Photos -x backup -x "**/*_thumb.jpg"
  locus -i D:/Photos -d D:/data.gdb -n Photos -m D:/Archive/[YEAR]/[MONTH]/
  locus -i D:/Photos -d D:/data.gdb -n Photos -m D:/Archive/[DATE]_[HASH] -a move --dry-run
  locus ? -m -a                                    （只看 -m 与 -a 的详细说明）

说明：普通文件夹输出 Shapefile；以 .gdb 结尾的输出路径创建/写入 File Geodatabase。
交互模式：双击或在终端中运行时进入，命令行参数视为输入的第一行；可以逐行输入参数，后输入的覆盖先前的（-x 为追加）；
  必需参数齐全时按回车开始执行，执行后按回车返回；--dry-run 切换开关；q 退出。
  值写成 ""（两个双引号）表示恢复默认；路径含空格时用双引号括起。
"#;
    s
}

/// ? 后面不带参数名时显示完整帮助；否则只显示指定参数，有未知名称时不打印任何内容
pub fn print(names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        print!("{}", help_text());
        return Ok(());
    }
    let bare = |s: &str| s.trim_start_matches('-').to_string();
    let mut picked: Vec<&OptSpec> = Vec::new();
    for name in names {
        let option = OPTIONS
            .iter()
            .find(|o| !bare(name).is_empty() && bare(name) == bare(o.short))
            .ok_or_else(|| format!("没有名为 {name} 的参数，无法显示它的帮助"))?;
        if !picked.iter().any(|o| o.short == option.short) {
            picked.push(option);
        }
    }
    for o in picked {
        println!("{}{}", left(o), if o.required { "   [必需]" } else { "" });
        println!("{}\n", o.detail);
    }
    Ok(())
}
