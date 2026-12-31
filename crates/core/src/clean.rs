//! Folders that can be regenerated: after deleting them, installing or building again brings them back.
//! Only counts when the matching project file sits next to it; the name alone is not enough.
use crate::key;
use crate::fsx::Entry;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct Rule {
    pub name: &'static str,
    /// One of these files must be in the same folder (`*.x` means an extension); empty means the name alone is clear enough
    pub beside: &'static [&'static str],
    /// End of the parent path (lower case, separated by /)
    pub under: &'static str,
    pub what: &'static str,
    pub back: &'static str,
}

const fn r(name: &'static str, beside: &'static [&'static str], under: &'static str, what: &'static str, back: &'static str) -> Rule {
    Rule { name, beside, under, what, back }
}

static RULES: &[Rule] = &[
    r("node_modules", &["package.json"], "", key!("Node packages"), "npm install"),
    r("target", &["cargo.toml"], "", key!("Rust build output"), "cargo build"),
    r(".next", &["package.json"], "", key!("Next.js build output"), key!("next build")),
    r(".nuxt", &["package.json"], "", key!("Nuxt build output"), key!("next build")),
    r(".turbo", &["package.json"], "", key!("Turbo cache"), key!("automatic")),
    r(".parcel-cache", &[], "", key!("Parcel cache"), key!("automatic")),
    r("build", &["build.gradle", "build.gradle.kts"], "", key!("Android / Java build output"), "gradle build"),
    r(".gradle", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"], "", key!("Gradle project cache"), key!("automatic")),
    r("pods", &["podfile"], "", key!("iOS packages"), "pod install"),
    r("obj", &["*.csproj"], "", key!(".NET build output"), "dotnet build"),
    r("__pycache__", &[], "", key!("Python cache"), key!("automatic")),
    r(".pytest_cache", &[], "", key!("pytest cache"), key!("automatic")),
    r("deriveddata", &[], "developer/xcode", key!("Xcode build output"), key!("next compile")),
    r("npm-cache", &[], "appdata/local", key!("npm download cache"), key!("automatic")),
    r("_cacache", &[], ".npm", key!("npm download cache"), key!("automatic")),
    r("cache", &[], "local/pip", key!("pip download cache"), key!("automatic")),
    r("registry", &[], ".cargo", key!("Rust package downloads"), key!("automatic")),
    r("caches", &[], ".gradle", key!("Gradle download cache"), key!("next build")),
];

pub fn rule(e: &Entry, parent: &Path, siblings: &[Entry]) -> Option<&'static Rule> {
    let name = e.name.to_lowercase();
    RULES.iter().filter(|r| r.name == name).find(|r| {
        let beside = r.beside.is_empty()
            || siblings.iter().any(|s| {
                let n = s.name.to_lowercase();
                !s.is_dir && r.beside.iter().any(|b| b.strip_prefix('*').map_or(n == *b, |x| n.ends_with(x)))
            });
        let under = r.under.is_empty()
            || format!("/{}", parent.to_string_lossy().to_lowercase().replace('\\', "/")).ends_with(&format!("/{}", r.under));
        beside && under
    })
}

/// Places nobody wants to see when looking for files or duplicates.
pub fn noise(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        ".git" | "node_modules" | "target" | ".next" | "__pycache__" | ".gradle" | ".svn" | "$recycle.bin" | "system volume information"
    )
}

/// Never touched when looking for duplicates: the system and installed programs. Duplicates are normal there and deleting them breaks things.
pub fn system(name: &str) -> bool {
    noise(name)
        || matches!(
            name.to_lowercase().as_str(),
            "windows" | "program files" | "program files (x86)" | "programdata" | "appdata" | "library" | "applications" | "system" | "usr" | "proc" | "sys" | "dev"
        )
}
