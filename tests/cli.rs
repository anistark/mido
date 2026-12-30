use std::process::{Command, Output};

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mido"));
    command
        .args(args)
        .env("COLORTERM", "truecolor")
        .env_remove("NO_COLOR");
    command
}

fn mido(args: &[&str]) -> Output {
    let config = tempfile::tempdir().unwrap();
    command(args)
        .env("MIDO_CONFIG_DIR", config.path())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_reader_that_stops_early_is_not_an_error() {
    let config = tempfile::tempdir().unwrap();
    for args in [
        &["-p", "README.md"][..],
        &["README.md"],
        &["themes"],
        &["completions", "bash"],
        &["--man"],
        &["--version"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = command(args)
            .env("MIDO_CONFIG_DIR", config.path())
            .stdout(writer)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.status);
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    }
}

#[test]
fn completions_print_a_script_for_each_shell() {
    for (shell, marker) in [
        ("bash", "_mido()"),
        ("zsh", "#compdef mido"),
        ("fish", "complete -c mido"),
        ("elvish", "edit:completion:arg-completer[mido]"),
        ("powershell", "Register-ArgumentCompleter"),
    ] {
        let out = mido(&["completions", shell]);
        assert!(out.status.success(), "{shell}");
        let script = stdout(&out);
        assert!(script.contains(marker), "{shell} script lacks {marker}");
        assert!(
            script.contains("no-color"),
            "{shell} script lacks the flags"
        );
    }
}

#[test]
fn completions_name_the_shells_they_know() {
    let out = mido(&["completions"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("bash, zsh, fish, elvish or powershell"));
    let out = mido(&["completions", "tcsh"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown shell `tcsh`"));
}

#[test]
fn no_color_prints_plain_text() {
    let page = "tests/fixtures/basic.md";
    let colored = stdout(&mido(&["-p", page]));
    assert!(colored.contains('\x1b'), "print mode is styled by default");
    let plain = stdout(&mido(&["-p", "--no-color", page]));
    assert!(!plain.contains('\x1b'));
    assert!(plain.contains("Basic"), "{plain}");
}

#[test]
fn version_into_a_pipe_is_the_banner_alone() {
    let out = mido(&["--version"]);
    assert!(out.status.success());
    let text = stdout(&out);
    let last = text.lines().last().unwrap_or_default();
    assert!(
        last.ends_with(concat!("v", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
}

#[test]
fn self_takes_update_and_nothing_else() {
    let out = mido(&["self"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("mido self update"));
    let out = mido(&["self", "destruct"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown command `mido self destruct`"));
}

#[test]
fn self_update_runs_nothing_for_a_build_it_did_not_install() {
    let out = mido(&["self", "update"]);
    assert!(!out.status.success());
    assert_eq!(stdout(&out), "");
}

#[test]
fn docs_prints_one_bundled_page_by_name() {
    for name in ["cli", "cli.md"] {
        let out = mido(&["docs", name]);
        assert!(out.status.success(), "mido docs {name}");
        let text = stdout(&out);
        assert!(text.contains("Command line"), "{text}");
        assert!(!text.contains('\x1b'));
    }
    let out = mido(&["docs", "nope"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("no page `nope`"), "{err}");
    assert!(err.contains("getting-started"), "{err}");
}

#[test]
fn a_missing_file_in_a_pipe_is_reported_as_missing() {
    for args in [&["no-such-file.md"][..], &["-p", "no-such-file.md"]] {
        let out = mido(args);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(err.contains("cannot read no-such-file.md"), "{err}");
    }
    let out = mido(&["new", "no-such-file.md"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("the editor needs a terminal"));
}
