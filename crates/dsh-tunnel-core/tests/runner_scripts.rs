use dsh_tunnel_core::{launch::*, process};
use std::{env, fs, path::PathBuf, time::Duration};
use tokio::process::Command;
#[tokio::test]
async fn bundled_runner_preserves_arguments_and_exit_code() {
    let d = tempfile::Builder::new()
        .prefix("runner test ")
        .tempdir()
        .unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/dsh-runner");
    let fake = d.path().join(if cfg!(windows) { "npx.cmd" } else { "npx" });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(&fake, "#!/bin/sh\necho \"$@\"\nexit \"$RC\"\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(&fake, "@echo off\r\necho %*\r\nexit /b %RC%\r\n").unwrap();
    let mut paths = vec![d.path().to_path_buf()];
    if cfg!(windows) {
        paths.extend(env::split_paths(&env::var_os("PATH").unwrap()))
    }
    for code in [0, 23] {
        let mut cmd = Command::new(root.join(if cfg!(windows) { "dsh.cmd" } else { "dsh" }));
        cmd.env("PATH", env::join_paths(&paths).unwrap())
            .env("RC", code.to_string())
            .current_dir(d.path())
            .args(["web", "--port", "32921", "--no-open"]);
        let out = process::run(&mut cmd, None, Duration::from_secs(3), 8192)
            .await
            .unwrap();
        assert_eq!(out.status.code(), Some(code));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace('"', "").trim(),
            "--yes @deepseek-ai/dsh web --port 32921 --no-open"
        )
    }
}
#[tokio::test]
async fn layout_and_no_open_inference() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().to_path_buf();
    let l = Layout {
        resources: p.clone(),
        home: p.clone(),
        dsh_home: p.clone(),
        isolated: true,
    };
    let r = Runtime::new(l.clone(), DEFAULT).unwrap();
    assert!(r.args.is_empty());
    assert!(r.executable.starts_with(p.join("dsh-runner")));
    assert_eq!(
        env::split_paths(&r.path).next().unwrap(),
        p.join("plugin-tools")
    );
    let cmd = r.command();
    let vars = cmd.as_std().get_envs().collect::<Vec<_>>();
    assert_eq!(
        vars.iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("path"))
            .count(),
        1
    );
    assert!(vars.iter().any(|(k,v)|*k=="DSH_TUNNEL_PNPM_PATH"&&v.unwrap()==p.join("pnpm/bin/pnpm.cjs")));
    for (n, supported) in [(7, false), (8, true)] {
        let r = Runtime::new(
            l.clone(),
            &format!("absent --yes @deepseek-ai/dsh@0.1.0-rc.{n}"),
        )
        .unwrap();
        let cmd = r.web(31992).await;
        let args = cmd.as_std().get_args().collect::<Vec<_>>();
        assert_eq!(args[0], "--yes");
        assert_eq!(args[2], "web");
        assert_eq!(args.last().unwrap() == &"--no-open", supported);
    }
}
#[cfg(unix)]
#[tokio::test]
async fn version_probe_finds_adjacent_node_and_bounds_stalls() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().to_path_buf();
    let l = Layout {
        resources: p.clone(),
        home: p.clone(),
        dsh_home: p.clone(),
        isolated: true,
    };
    for (file, body) in [
        ("dsh", "#!/usr/bin/env node\n"),
        ("node", "#!/bin/sh\necho 0.1.0-rc.8\n"),
        ("stall", "#!/bin/sh\nsleep 20\n"),
    ] {
        fs::write(p.join(file), body).unwrap();
        fs::set_permissions(p.join(file), fs::Permissions::from_mode(0o755)).unwrap()
    }
    for (name, hit) in [("dsh", true), ("stall", false)] {
        let rt = Runtime::new(l.clone(), &format!("'{}'", p.join(name).display())).unwrap();
        let start = std::time::Instant::now();
        assert_eq!(rt.supports_no_open().await, hit);
        assert!(start.elapsed() < Duration::from_secs(8))
    }
}

#[tokio::test]
async fn default_probes_once_and_custom_package_preserves_gui_path() {
    let dir = tempfile::Builder::new()
        .prefix("tools with spaces ")
        .tempdir()
        .unwrap();
    let p = dir.path().to_path_buf();
    let layout = Layout {
        home: p.clone(),
        resources: p.clone(),
        dsh_home: p.join("dsh home"),
        isolated: true,
    };
    let rt = Runtime::new(layout.clone(), DEFAULT).unwrap();
    fs::create_dir_all(rt.executable.parent().unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(
            &rt.executable,
            "#!/bin/sh\necho \"$@\" >> probe\necho 0.2.2-rc.5\n",
        )
        .unwrap();
        fs::set_permissions(&rt.executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(
        &rt.executable,
        "@echo off\r\necho %~1>>probe\r\necho 0.2.2-rc.5\r\n",
    )
    .unwrap();
    assert!(rt.supports_no_open().await);
    assert!(rt.supports_no_open().await);
    assert_eq!(
        fs::read_to_string(p.join("probe")).unwrap().trim(),
        "--version"
    );
    let custom = Runtime::new(
        layout,
        &format!(
            "\"{}\" --yes --package=@deepseek-ai/dsh@0.1.0-rc.7 dsh",
            rt.executable.display()
        ),
    )
    .unwrap();
    assert!(!custom.supports_no_open().await);
    let dirs: Vec<_> = env::split_paths(&custom.path).collect();
    assert_eq!(dirs[0], p.join("plugin-tools"));
    assert_eq!(dirs[1], p.join("dsh-runner"));
    #[cfg(target_os = "macos")]
    assert!(
        dirs.contains(&PathBuf::from("/opt/homebrew/bin"))
            && dirs.contains(&PathBuf::from("/usr/local/bin"))
    );
    #[cfg(windows)]
    assert!(dirs.contains(&PathBuf::from(env::var_os("APPDATA").unwrap()).join("npm")));
    let cmd = custom.web(33920).await;
    let args: Vec<_> = cmd.as_std().get_args().collect();
    assert_eq!(
        args,
        [
            "--yes",
            "--package=@deepseek-ai/dsh@0.1.0-rc.7",
            "dsh",
            "web",
            "--port",
            "33920"
        ]
    );
    assert_eq!(
        cmd.as_std()
            .get_envs()
            .filter(|(k, _)| k.eq_ignore_ascii_case("DSH_HOME"))
            .count(),
        1
    );
}
