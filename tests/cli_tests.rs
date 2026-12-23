// 命令行解析、帮助文本、交互参数的测试
use locus::{
    args::{self, Action, Args, EXTENSIONS},
    help,
    settings::{split_line, Settings},
};

fn a(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// -i 必须是存在的文件夹，统一用当前目录
fn parse(extra: &[&str]) -> Result<Args, String> {
    let mut v = a(&["-i", ".", "-d", "out", "-n", "p"]);
    v.extend(a(extra));
    args::parse(&v)
}

fn err(extra: &[&str]) -> String {
    parse(extra).err().expect("应当报错")
}

#[test]
fn defaults() {
    let x = parse(&[]).unwrap();
    assert!(x.recursive && !x.overwrite && !x.dry_run);
    assert_eq!((x.action, x.crs.as_str(), x.jobs), (Action::Copy, "EPSG:4326", 0));
    assert_eq!(x.extensions, EXTENSIONS);
    assert!(x.template.is_none() && x.excludes.is_empty());
}

#[test]
fn all_options_are_parsed() {
    let x = parse(&["-m", "arc/", "-a", "MOVE", "--dry-run", "-r", "n", "-cs", "4490", "-e", ".JPG,heic", "-o", "y", "-j", "2"]).unwrap();
    assert!(!x.recursive && x.overwrite && x.dry_run);
    assert_eq!((x.action, x.crs.as_str(), x.jobs), (Action::Move, "4490", 2));
    assert_eq!(x.extensions, ["jpg", "heic"]);
}

#[test]
fn exclude_appends_and_empty_string_clears() {
    assert_eq!(parse(&["-x", "a", "-x", "b"]).unwrap().excludes, ["a", "b"]);
    assert_eq!(parse(&["-x", "a", "-x", "", "-x", "c"]).unwrap().excludes, ["c"]);
}

#[test]
fn invalid_values_are_rejected() {
    assert!(err(&["-a", "move"]).contains("-m"));
    assert!(err(&["-a", "link", "-m", "arc/"]).contains("-a"));
    assert!(err(&["-r", "yes"]).contains("-r"));
    assert!(err(&["-e", "bmp"]).contains("bmp"));
    assert!(err(&["-j", "0"]).contains("-j"));
    assert!(err(&["-zz", "1"]).contains("未知参数"));
    assert!(err(&["-x"]).contains("缺少取值"));
    assert!(args::parse(&a(&["-i", ".", "-d", "out"])).err().unwrap().contains("-n"));
    assert!(args::parse(&a(&["-i", ".", "-d", "out", "-n", "a.b"])).is_err());
}

#[test]
fn help_and_usage_list_every_option() {
    let text = help::help_text();
    for name in ["-i", "-d", "-n", "-m", "-a", "--dry-run", "--undo", "-r", "-cs", "-e", "-x", "-o", "-j"] {
        assert!(text.contains(name), "帮助缺少 {name}");
    }
    assert!(help::usage_line().starts_with("用法：locus -i"));
}

#[test]
fn option_help_lookup() {
    assert!(help::print(&a(&["-m", "a", "dry-run", "--undo"])).is_ok());
    assert!(help::print(&a(&["-i", "-zz"])).unwrap_err().contains("-zz"));
}

#[test]
fn split_line_handles_quotes_and_backslashes() {
    let line = r#"-i "C:\My Photos" -x "" -n a""b "say ""hi""""#;
    assert_eq!(split_line(line).unwrap(), ["-i", r"C:\My Photos", "-x", "", "-n", "ab", r#"say "hi""#]);
    assert!(split_line(r#"-i "abc"#).is_err());
}

#[test]
fn interactive_settings_override_append_and_reset() {
    let mut s = Settings::default();
    assert_eq!(s.missing_required(), ["-i", "-d", "-n"]);
    s.apply(&a(&["-i", ".", "-d", "out", "-n", "p", "-x", "a", "-o", "y"])).unwrap();
    s.apply(&a(&["-n", "q", "-x", "b", "--dry-run"])).unwrap();
    assert!(s.missing_required().is_empty());
    let x = args::parse(&s.tokens()).unwrap();
    assert_eq!((x.name.as_str(), x.dry_run, x.overwrite), ("q", true, true));
    assert_eq!(x.excludes, ["a", "b"]);

    s.apply(&a(&["-x", "", "-o", "", "--dry-run"])).unwrap();
    let x = args::parse(&s.tokens()).unwrap();
    assert!(x.excludes.is_empty() && !x.overwrite && !x.dry_run);
    let table = s.describe();
    assert!(table.lines().any(|l| l.contains("-o") && l.ends_with('n')));
    assert!(table.lines().any(|l| l.contains("-m") && l.ends_with("未设置")));
}

#[test]
fn interactive_line_with_an_error_changes_nothing() {
    let mut s = Settings::default();
    assert!(s.apply(&a(&["-n", "p", "-r", "maybe"])).is_err());
    assert!(s.tokens().is_empty());
}
