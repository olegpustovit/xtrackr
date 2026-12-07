//! Stamps the git SHA into the binary for GET /healthz.
//! XTRACKR_BUILD_SHA overrides; otherwise `git rev-parse HEAD`; otherwise "uncommitted".
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=XTRACKR_BUILD_SHA");
    let sha = std::env::var("XTRACKR_BUILD_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(git_head)
        .unwrap_or_else(|| "uncommitted".to_owned());
    // Keep it safe to embed in a JSON string.
    let sha: String = sha
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        .take(64)
        .collect();
    println!("cargo:rustc-env=XTRACKR_BUILD_SHA={sha}");
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn git_head() -> Option<String> {
    // Rebuild when HEAD moves: watch HEAD, the branch ref and packed-refs (only files that exist).
    let branch =
        git(&["symbolic-ref", "-q", "HEAD"]).and_then(|r| git(&["rev-parse", "--git-path", &r]));
    let watched = [
        git(&["rev-parse", "--git-path", "HEAD"]),
        branch,
        git(&["rev-parse", "--git-path", "packed-refs"]),
    ];
    for path in watched.into_iter().flatten() {
        if Path::new(&path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    git(&["rev-parse", "HEAD"])
}
