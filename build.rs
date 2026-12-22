// 按目标平台在项目根目录的 vcpkg_installed/<triplet> 中查找运行时文件：
//   Windows：把 DLL 复制到 exe 旁边；Linux/macOS：写入 rpath
//   PROJ 数据：复制到 exe 旁边的 share/proj9，并为 cargo run / test 设置 PROJ_DATA
use std::{env, fs, io, path::{Path, PathBuf}};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let var = |name: &str| env::var(name).expect(name);
    let triplet = match var("TARGET").as_str() {
        "x86_64-pc-windows-msvc" => "x64-windows",
        "x86_64-unknown-linux-gnu" => "x64-linux-dynamic",
        "aarch64-apple-darwin" => "arm64-osx-dynamic",
        other => {
            println!("cargo:warning=未适配的目标平台 {other}，跳过 vcpkg 配置");
            return;
        }
    };
    let root = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("vcpkg_installed").join(triplet);
    // Rust 在 MSVC 下始终链接发行版 CRT，所以 debug/release 都使用 vcpkg 的发行版库
    let (bin, lib, proj) = (root.join("bin"), root.join("lib"), root.join("share").join("proj"));
    for p in [&bin, &lib, &proj] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    if !root.is_dir() {
        println!("cargo:warning=找不到 {}，请先运行 vcpkg install --triplet {triplet}", root.display());
        return;
    }

    // 输出目录 = OUT_DIR 中 build 目录的上一级。新旧两种布局层数不同，不能按层数推算：
    //   旧：target/<profile>/build/<包名-哈希>/out
    //   新：target/<profile>/build/<包名>/<哈希>/out
    let out_dir = PathBuf::from(var("OUT_DIR"));
    let profile_dir = out_dir
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR 结构异常");
    let dests = [profile_dir.to_path_buf(), profile_dir.join("deps")];
    let windows = var("CARGO_CFG_TARGET_OS") == "windows";

    for dest in &dests {
        if windows {
            copy_files(&bin, dest, Some("dll"));
        }
        copy_files(&proj, &dest.join("share").join("proj9"), None);
    }
    if !windows {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
    if proj.join("proj.db").is_file() {
        println!("cargo:rustc-env=PROJ_DATA={}", proj.display());
    }
}

// 复制 from 目录下的文件到 to 目录；ext 为 Some 时只复制该扩展名
fn copy_files(from: &Path, to: &Path, ext: Option<&str>) {
    let result = (|| -> io::Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let path = entry?.path();
            let wanted = ext.is_none_or(|x| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(x)));
            if let (true, true, Some(name)) = (wanted, path.is_file(), path.file_name()) {
                fs::copy(&path, to.join(name))?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        println!("cargo:warning=复制 {} 到 {} 失败：{e}", from.display(), to.display());
    }
}
