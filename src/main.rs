mod archive;
mod args;
mod help;
mod interactive;
mod journal;
mod meta;
mod output;
mod scan;
mod template;

use archive::{Item, Planner, State};
use args::{Action, Args};
use journal::{Entry, Journal};
use meta::Meta;
use rayon::prelude::*;
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};
use template::Template;

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

fn check_interrupt() -> Result<(), Box<dyn Error>> {
    if INTERRUPTED.load(Ordering::SeqCst) {
        return Err("已被 Ctrl+C 中断".into());
    }
    Ok(())
}

pub struct Record {
    pub source: PathBuf,
    pub source_text: String,
    pub new_text: Option<String>,
    pub file_name: Option<String>,
    pub taken_text: Option<String>,
    pub meta: Meta,
    hash: String,
    companions: Vec<PathBuf>,
    items: Vec<Item>,
    errors: Vec<String>,
}

fn extract(group: scan::Group, need_hash: bool) -> Record {
    let source = group.main;
    let mut errors = Vec::new();
    let meta = meta::read(&source).unwrap_or_else(|e| {
        errors.push(e);
        Meta::default()
    });
    let hash = if need_hash { archive::hash(&source).unwrap_or_default() } else { String::new() };
    Record {
        source_text: source.to_string_lossy().into_owned(),
        file_name: source.file_name().map(|n| n.to_string_lossy().into_owned()),
        taken_text: meta.taken.map(|t| format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t[0], t[1], t[2], t[3], t[4], t[5])),
        source,
        new_text: None,
        meta,
        hash,
        companions: group.companions,
        items: Vec::new(),
        errors,
    }
}

/// 计算全部目标路径，不改动任何文件
fn plan(records: &mut [Record], template: &Template) -> Result<(), Box<dyn Error>> {
    let mut planner = Planner::default();
    for r in records {
        check_interrupt()?;
        if template.uses("HASH") && r.hash.is_empty() {
            return Err(format!("无法读取：{}", r.source_text).into());
        }
        let dest = std::path::absolute(template.render(&r.source, &r.meta, &r.hash))?;
        let sources: Vec<&Path> = std::iter::once(&r.source).chain(&r.companions).map(PathBuf::as_path).collect();
        r.items = planner.plan(&sources, &dest).map_err(|e| format!("归档 {} 失败：{e}", r.source_text))?;
        r.new_text = r.items.first().map(|i| i.to.to_string_lossy().into_owned());
    }
    Ok(())
}

fn describe(item: &Item, action: Action) -> &'static str {
    match (item.state, action) {
        (State::Duplicate, Action::Move) => "duplicate (source kept)",
        (State::Duplicate, _) => "duplicate",
        (State::New, Action::Copy) => "copy",
        (State::New, Action::Move) => "move",
        (State::New, Action::Hardlink) => "hardlink",
    }
}

fn csv_line(fields: &[&str]) -> String {
    let quoted: Vec<String> = fields.iter().map(|f| format!("\"{}\"", f.replace('"', "\"\""))).collect();
    quoted.join(",") + "\r\n"
}

fn report_path(output: &Path, name: &str) -> PathBuf {
    // GDB 的报告放在 .gdb 的上一级
    let dir = if output::is_gdb(output) { output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")) } else { output };
    dir.join(format!("{name}_report.csv"))
}

fn journal_path(output: &Path, name: &str) -> PathBuf {
    report_path(output, name).with_file_name(format!("{name}_journal.jsonl"))
}

/// 每个归档文件一行
fn write_report(path: &Path, records: &[Record], scan_notes: &[(&str, String)], action: Option<Action>, result: &str) -> std::io::Result<()> {
    let mut csv = String::from("\u{feff}") + &csv_line(&["SRC_PATH", "NEW_PATH", "GEO", "ARCHIVE", "RESULT", "MESSAGE"]);
    for r in records {
        let geo = if r.meta.position.is_some() { "yes" } else { "no" };
        let message = r.errors.iter().chain(&r.meta.warning).cloned().collect::<Vec<_>>().join("；");
        if r.items.is_empty() {
            csv += &csv_line(&[&r.source_text, "", geo, "", result, &message]);
        }
        for i in &r.items {
            let how = action.map_or("", |a| describe(i, a));
            csv += &csv_line(&[&i.from.to_string_lossy(), &i.to.to_string_lossy(), geo, how, result, &message]);
        }
    }
    for (status, message) in scan_notes {
        csv += &csv_line(&["", "", "", status, result, message]);
    }
    fs::write(path, csv)
}

/// 返回是否有单个文件出错
fn run(args: Args) -> Result<bool, Box<dyn Error>> {
    // 在改动任何文件之前检查完所有参数
    let template = args.template.as_deref().map(Template::parse).transpose()?;
    output::configure_proj()?;
    let target = output::spatial_ref(&args.crs)?;
    let out = std::path::absolute(&args.output)?;

    // 先处理上次中断遗留的操作
    let base = report_path(&out, "x").parent().map(Path::to_path_buf).unwrap_or_default();
    for journal in journal::pending(&base) {
        if args.dry_run {
            eprintln!("警告：存在未完成的运行，实际执行时会先回滚：{}", journal.display());
            continue;
        }
        eprintln!("发现上次未完成的运行，正在回滚：{}", journal.display());
        let problems = journal::revert(&journal)?;
        if !problems.is_empty() {
            return Err(format!("回滚未完成，请处理后重试：{}", problems.join("；")).into());
        }
    }

    let name = output::resolve_name(&out, &args.name, args.overwrite, |n| report_path(&out, n).exists() || journal_path(&out, n).exists())?;

    let mut excluded = vec![out.clone()];
    if let Some(t) = &template {
        let root = t.root();
        let (r, i) = (std::path::absolute(&root)?, std::path::absolute(&args.input)?);
        if i.starts_with(&r) {
            eprintln!("警告：归档根目录包含输入目录，再次运行时可能扫描到已归档的照片");
        }
        excluded.push(root);
    }
    let scan = scan::scan(&args, &excluded)?;
    println!("找到 {} 张照片", scan.groups.len());

    let pool = rayon::ThreadPoolBuilder::new().num_threads(args.jobs).build()?;
    let need_hash = template.as_ref().is_some_and(|t| t.uses("HASH"));
    let mut records: Vec<Record> = pool.install(|| scan.groups.into_par_iter().map(|g| extract(g, need_hash)).collect());

    let mut notes: Vec<(&str, String)> = scan.skipped.iter().map(|(e, n)| ("skipped", format!("跳过扩展名 [{e}] 的文件 {n} 个"))).collect();
    notes.extend(scan.errors.iter().map(|e| ("error", e.clone())));

    let action = template.as_ref().map(|_| args.action);
    if let Some(t) = &template {
        plan(&mut records, t)?;
    }
    let geo = records.iter().filter(|r| r.meta.position.is_some()).count();
    let count = |state| records.iter().flat_map(|r| &r.items).filter(|i| i.state == state).count();
    println!("有坐标 {geo}，无坐标 {}", records.len() - geo);
    if let Some(a) = action {
        println!("归档动作 {a:?}：处理 {} 个文件，重复跳过 {}", count(State::New), count(State::Duplicate));
    }
    if !scan.skipped.is_empty() {
        let list: Vec<String> = scan.skipped.iter().map(|(e, n)| format!("{}×{n}", if e.is_empty() { "无扩展名" } else { e })).collect();
        println!("已跳过不处理的文件：{}", list.join("，"));
    }
    if args.dry_run {
        let file = PathBuf::from(format!("{name}_plan.csv"));
        write_report(&file, &records, &notes, action, "dry-run")?;
        println!("预览完成，计划文件：{}", file.display());
        return Ok(false);
    }

    let report = report_path(&out, &name);
    let journal_file = journal_path(&out, &name);
    let report_dir = report.parent().ok_or("无法确定报告目录")?;
    fs::create_dir_all(report_dir)?;
    let mut journal = Journal::create(&journal_file)?;

    // 归档和写图层作为一个整体，任一步失败都回滚
    let applied = (|| -> Result<(Option<output::LayerChange>, usize), Box<dyn Error>> {
        for item in records.iter().flat_map(|r| &r.items).filter(|i| i.state == State::New) {
            check_interrupt()?;
            journal.execute(item, args.action).map_err(|e| format!("归档 {} 失败：{e}", item.from.display()))?;
        }
        check_interrupt()?;
        let points: Vec<&Record> = records.iter().filter(|r| r.meta.position.is_some()).collect();
        if points.is_empty() {
            return Ok((None, 0));
        }
        let change = output::LayerChange::inspect(&out, &name)?;
        journal.log(&Entry::Layer(change.clone()))?;
        change.backup()?;
        journal.log(&Entry::BackupDone)?;
        let split = output::write(&out, &name, &points, &target)?;
        journal.log(&Entry::LayerDone { fingerprint: output::fingerprint(&out, &name)? })?;
        check_interrupt()?;
        Ok((Some(change), split))
    })();
    let applied = applied.and_then(|v| {
        journal.log(&Entry::Commit)?;
        Ok(v)
    });
    drop(journal);

    let (change, split) = match applied {
        Ok(v) => v,
        Err(e) => {
            eprintln!("执行失败，正在回滚：{e}");
            let problems = journal::revert(&journal_file)?;
            let status = if problems.is_empty() { "rolled-back" } else { "rollback-incomplete" };
            write_report(&report, &records, &notes, action, status)?;
            if !problems.is_empty() {
                return Err(format!("回滚未完成：{}。处理后运行 --undo {}", problems.join("；"), journal_file.display()).into());
            }
            return Err(format!("已回滚本次全部改动。原因：{e}").into());
        }
    };
    if let Some(c) = &change {
        c.discard_backup();
    }
    write_report(&report, &records, &notes, action, "ok")?;

    let failed = records.iter().filter(|r| !r.errors.is_empty()).count() + scan.errors.len();
    println!("出错 {failed}\n报告：{}\n撤销：locus --undo \"{}\"", report.display(), journal_file.display());
    if split > 0 {
        eprintln!("警告：{split} 条记录的路径超过 254 字节，已续写到 SRC_PATH2/NEW_PATH2 等字段");
    }
    match change {
        Some(_) => println!("图层：{}（{name}）", out.display()),
        None => println!("没有带坐标的照片，未生成图层"),
    }
    Ok(failed > 0)
}

fn undo(path: &str) -> Result<bool, Box<dyn Error>> {
    output::configure_proj()?;
    let path = Path::new(path);
    // 正在运行中的日志不能撤销
    fs::File::open(path)?.try_lock_shared().map_err(|_| "该日志正被另一个 locus 使用")?;
    let problems = journal::revert(path)?;
    for p in &problems {
        eprintln!("未撤销：{p}");
    }
    if problems.is_empty() {
        println!("已撤销");
    }
    Ok(!problems.is_empty())
}

fn main() -> ExitCode {
    let tokens: Vec<String> = std::env::args().skip(1).collect();
    if tokens.first().is_some_and(|t| t == "?") {
        return match help::print(&tokens[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[ERROR] {e}");
                ExitCode::from(2)
            }
        };
    }
    // 执行中按 Ctrl+C 走回滚；交互模式等待输入时直接退出
    let handler = ctrlc::set_handler(|| {
        if RUNNING.load(Ordering::SeqCst) {
            INTERRUPTED.store(true, Ordering::SeqCst);
        } else {
            std::process::exit(130);
        }
    });
    if let Err(e) = handler {
        eprintln!("[ERROR] {e}");
        return ExitCode::from(2);
    }
    if tokens.is_empty() {
        interactive::run();
        return ExitCode::SUCCESS;
    }
    RUNNING.store(true, Ordering::SeqCst);
    let result = match tokens.as_slice() {
        [flag, path] if flag == "--undo" => undo(path),
        _ => args::parse(&tokens).map_err(Into::into).and_then(run),
    };
    match result {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::from(1),
        Err(e) => {
            eprintln!("[ERROR] {e}");
            ExitCode::from(2)
        }
    }
}
