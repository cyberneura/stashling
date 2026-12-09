use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    emit_build_time();
    tauri_build::build()
}

/// Embeds the build time as `STASHLING_BUILT_AT` (seconds since 1970, UTC) for the About pane.
fn emit_build_time() {
    // The reproducible-builds convention: when set, it stands for the build time.
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let built_at = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs())
        });
    println!("cargo:rustc-env=STASHLING_BUILT_AT={built_at}");
    // Cargo reruns this script only when something it watches changes, so a release build that only
    // changed sources would keep an old time. Watching a path that never exists reruns it every time.
    // Development builds leave that out so they are not recompiled on every run; their time can be old.
    if std::env::var("PROFILE").is_ok_and(|profile| profile == "release") {
        println!("cargo:rerun-if-changed=rerun-on-every-release-build");
    }
}
