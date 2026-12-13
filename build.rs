#[path = "build_support/handbook.rs"]
mod handbook;

fn main() {
    println!("cargo:rerun-if-env-changed=GITHUB_REF_NAME");
    println!("cargo:rerun-if-env-changed=GITHUB_REF_TYPE");
    if let Some(tag) = std::env::var("GITHUB_REF_NAME")
        .ok()
        .filter(|_| std::env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag"))
        .and_then(|tag| tag.strip_prefix("desktop-preview-").map(str::to_owned))
    {
        if !tag.is_empty()
            && tag
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
        {
            println!("cargo:rustc-env=DRDJ_BUILD_RELEASE_VERSION={tag}");
        }
    }
    handbook::generate();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Nested Slint window constructors exceed the default 1 MiB main stack
        // even in optimized builds.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bin=drdjpro-ui-spike=/STACK:4194304");
        }
        const ICON: &str = "res/branding/dr-dj-pro.ico";
        println!("cargo:rerun-if-changed={ICON}");
        winresource::WindowsResource::new()
            .set_icon(ICON)
            .set("ProductName", "Dr. DJ Pro")
            .set("FileDescription", "Dr. DJ Pro")
            .compile_for("drdjpro-ui-spike")
            .expect("embed Windows application icon");
    }
    // Track the actual checkout (including worktree ref paths), not a build-time
    // timestamp. Source archives without Git explicitly identify an unknown commit.
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|value| value.trim().to_owned())
    };
    for name in [
        "HEAD".to_owned(),
        git(&["symbolic-ref", "-q", "HEAD"]).unwrap_or_default(),
        "packed-refs".to_owned(),
    ] {
        if !name.is_empty() {
            if let Some(path) = git(&["rev-parse", "--git-path", &name]) {
                if std::path::Path::new(&path).exists() {
                    println!("cargo:rerun-if-changed={path}");
                }
            }
        }
    }
    let commit = git(&["rev-parse", "HEAD"])
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=DRDJ_BUILD_COMMIT={commit}");
    println!(
        "cargo:rustc-env=DRDJ_BUILD_TARGET={}",
        std::env::var("TARGET").expect("Cargo target")
    );
    println!(
        "cargo:rustc-env=DRDJ_BUILD_PROFILE={}",
        std::env::var("PROFILE").expect("Cargo profile")
    );
    // Headless accessibility tests must also work without CI environment variables.
    let config = slint_build::CompilerConfiguration::new()
        .with_debug_info(true)
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations("translations");
    slint_build::compile_with_config("ui/app.slint", config).expect("Failed to compile Slint UI");
}
