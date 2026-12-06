// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use forge::Result;

fn wait_for(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if ready() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn evaluated(root: &Path, log: &Path, name: &str) -> Result<()> {
    let cache = root.join("Build/Native/Definitions");
    if wait_for(Duration::from_secs(8), || {
        fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                entry.path().extension().is_some_and(|ext| ext == "json")
                    && fs::read_to_string(entry.path()).is_ok_and(|text| text.contains(name))
            })
    }) {
        return Ok(());
    }
    Err(format!(
        "watch did not evaluate {name}:\n{}",
        fs::read_to_string(log)?
    )
    .into())
}

#[test]
fn watches_registration_changes_and_project_engine_overrides() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path().join("workspace");
    let home = fixture.path().join("home");
    let manifest = home.join(".o3de/o3de_manifest.json");
    let first = fixture.path().join("first");
    let second = fixture.path().join("second");
    let (user_directory, settings_file) = if cfg!(windows) {
        ("User", "Project.JSON")
    } else {
        ("user", "project.json")
    };
    fs::create_dir_all(manifest.parent().unwrap())?;
    fs::create_dir(&root)?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(root.join("project.json"), r#"{"project_name":"Fixture"}"#)?;
    let define = |project: &Path, target| {
        fs::write(
            project.join("FORGE"),
            format!("lib = new Library {{ name = \"{target}\"; linkage = Linkage.INTERFACE }}\n"),
        )
    };
    for (project, name) in [(&first, "FirstProbe"), (&second, "SecondProbe")] {
        fs::create_dir_all(project.join(user_directory))?;
        fs::write(project.join(".forgeconfig"), "")?;
        fs::write(
            project.join("project.json"),
            r#"{"project_name":"Selected"}"#,
        )?;
        define(project, name)?;
    }
    let register = |directory: &Path| {
        forge::ninja::write_changed(
            &manifest,
            serde_json::json!({"projects":[directory]})
                .to_string()
                .as_bytes(),
        )
    };
    register(&first)?;
    #[cfg(unix)]
    let watch_home = {
        let link = fixture.path().join("watch-home");
        std::os::unix::fs::symlink(&home, &link)?;
        link
    };
    #[cfg(not(unix))]
    let watch_home = home;
    let log = fixture.path().join("watch.log");
    let output = File::create(&log)?;
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&root)
        .env("USERPROFILE", &watch_home)
        .env("HOME", &watch_home)
        .args(["watch", "--project", "Selected"])
        .stderr(output.try_clone()?)
        .stdout(output)
        .spawn()?;
    let evaluated = |name| evaluated(&root, &log, name);
    let diagnostic = |message: &str| -> Result<()> {
        if wait_for(Duration::from_secs(8), || {
            fs::read_to_string(&log).is_ok_and(|text| text.contains(message))
        }) {
            return Ok(());
        }
        Err(format!("missing {message}:\n{}", fs::read_to_string(&log)?).into())
    };
    let result = (|| -> Result<()> {
        evaluated("FirstProbe")?;
        register(&second)?;
        evaluated("SecondProbe")?;
        define(&second, "MovedProjectEdit")?;
        evaluated("MovedProjectEdit")?;
        let replacement = fixture.path().join("replacement");
        fs::create_dir_all(replacement.join(user_directory))?;
        fs::copy(
            second.join("project.json"),
            replacement.join("project.json"),
        )?;
        define(&replacement, "ReplacedProject")?;
        fs::rename(&second, fixture.path().join("previous"))?;
        fs::rename(&replacement, &second)?;
        evaluated("ReplacedProject")?;
        define(&second, "ReplacedProjectEdit")?;
        evaluated("ReplacedProjectEdit")?;
        let settings = second.join(user_directory).join(settings_file);
        fs::write(&settings, r#"{"engine_path":"."}"#)?;
        diagnostic("no engine.json at")?;
        define(&second, "RestoredSettings")?;
        fs::remove_file(settings)?;
        evaluated("RestoredSettings")?;
        fs::remove_file(&manifest)?;
        diagnostic("no registered project matches Selected")?;
        define(&first, "RegisteredAgain")?;
        register(&first)?;
        evaluated("RegisteredAgain")
    })();
    watcher.kill()?;
    watcher.wait()?;
    result
}

#[test]
fn watches_restricted_overlay_creation_edits_and_registration_changes() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let engine = fixture.path().join("Engine");
    let home = fixture.path().join("home");
    let manifest = home.join(".o3de/o3de_manifest.json");
    fs::create_dir_all(manifest.parent().unwrap())?;
    fs::create_dir(&engine)?;
    fs::write(engine.join(".forgeconfig"), "")?;
    fs::write(
        engine.join("engine.json"),
        r#"{"engine_name":"Engine","restricted":"FixturePAL"}"#,
    )?;
    fs::write(
        engine.join("FORGE"),
        r#"lib = new Library { name = "RestrictedWatchProbe"; linkage = Linkage.INTERFACE }"#,
    )?;
    let first = fixture.path().join("FirstRegistration");
    let second = fixture.path().join("SecondRegistration");
    let register = |directories: &[&Path]| {
        forge::ninja::write_changed(
            &manifest,
            &serde_json::to_vec(&serde_json::json!({"restricted": directories}))?,
        )
    };
    for (registration, name) in [(&first, "FixturePAL"), (&second, "OtherPAL")] {
        fs::create_dir(registration)?;
        fs::write(
            registration.join("restricted.json"),
            serde_json::to_vec(&serde_json::json!({"restricted_name": name}))?,
        )?;
    }
    let overlay = |root: &Path, marker| -> Result<()> {
        let folder = root.join("ExampleConsole");
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join("FORGE"),
            format!(
                r#"extension = new TargetExtension {{
    name = "RestrictedWatchProbe"
    compile_definitions {{
        public {{
            "{marker}"
        }}
    }}
}}
"#
            ),
        )?;
        Ok(())
    };
    register(&[&first])?;
    let log = fixture.path().join("watch.log");
    let output = File::create(&log)?;
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&engine)
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .args(["watch", "--platform", "ExampleConsole"])
        .stderr(output.try_clone()?)
        .stdout(output)
        .spawn()?;
    let result = (|| -> Result<()> {
        let seen = |name| evaluated(&engine, &log, name);
        seen("RestrictedWatchProbe")?;
        overlay(&first, "FIRST_CREATED")?;
        seen("FIRST_CREATED")?;
        overlay(&first, "FIRST_EDITED")?;
        seen("FIRST_EDITED")?;
        overlay(&second, "SECOND_CREATED")?;
        let local = engine.join("restricted");
        overlay(&local, "LOCAL_FALLBACK")?;
        register(&[&second])?;
        seen("LOCAL_FALLBACK")?;
        forge::ninja::write_changed(
            &second.join("restricted.json"),
            br#"{"restricted_name":"FixturePAL"}"#,
        )?;
        seen("SECOND_CREATED")?;
        overlay(&second, "SECOND_EDITED")?;
        seen("SECOND_EDITED")?;
        register(&[])?;
        overlay(&local, "LOCAL_CREATED")?;
        seen("LOCAL_CREATED")?;
        overlay(&local, "LOCAL_EDITED")?;
        seen("LOCAL_EDITED")
    })();
    watcher.kill()?;
    watcher.wait()?;
    result
}

#[test]
fn watches_registered_sources_under_an_excluded_directory() -> Result<()> {
    watch_registered_sources("ninja")
}

#[test]
fn native_watches_registered_sources_under_an_excluded_directory() -> Result<()> {
    watch_registered_sources("native")
}

fn watch_registered_sources(executor: &str) -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path().join("project");
    let external = root.join("cache/registered");
    fs::create_dir_all(external.join("Assets/Runtime"))?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"WatchProbe","external_subdirectories":["cache/registered"]}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
application = new Application {
    name = "WatchProbe"

    compatibility {
        requires {
            build.features == List("configured", "executor", "watcher")
        }
    }

    sources {
        new {
            files {
                "probe.cpp"
            }
        }
    }
    dependencies { private { "External" } }
}"#,
    )?;
    fs::write(
        root.join("probe.cpp"),
        "extern \"C\" int version();\nint main() { return version(); }\n",
    )?;
    fs::write(
        external.join("FORGE"),
        r#"
library = new Library {
    name = "External"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                glob("Assets/Runtime/*.cpp")
            }
        }
    }
    link_options { private { when (build.target.platform == "Linux") { "-Wl,--no-undefined" } } }
}"#,
    )?;
    let source = external.join("Assets/Runtime/version.cpp");
    let revision = |value| {
        format!(
            r#"
#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
extern "C" EXPORT int version() {{ return {value}; }}
"#
        )
    };
    fs::write(&source, revision(11))?;
    let log = fixture.path().join("watch.log");
    let output = File::create(&log)?;
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&root)
        .args([
            "watch",
            "--set:build.features=[\"configured\"]",
            "--feature=watcher",
            "build",
            "--set:build.configuration=Profile",
            "--feature=executor",
            "--executor",
            executor,
            "--target",
            "WatchProbe",
        ])
        .stderr(output.try_clone()?)
        .stdout(output)
        .spawn()?;
    let result = (|| -> Result<()> {
        let name = format!("WatchProbe{}", std::env::consts::EXE_SUFFIX);
        let executable = || {
            fs::read_dir(root.join("Build/Native"))
                .ok()?
                .flatten()
                .flat_map(|entry| fs::read_dir(entry.path()).into_iter().flatten().flatten())
                .map(|entry| entry.path().join("bin/Profile").join(&name))
                .find(|path| path.is_file())
        };
        let runs = |value| {
            executable()
                .and_then(|path| Command::new(path).status().ok())
                .and_then(|status| status.code())
                == Some(value)
        };
        if !wait_for(Duration::from_secs(60), || runs(11)) {
            return Err(format!(
                "initial watched build failed:\n{}",
                fs::read_to_string(&log)?
            )
            .into());
        }
        fs::write(&source, "#error FORGE_WATCH_EDIT\n")?;
        // A native notification must arrive before the thirty-second periodic reconciliation.
        if !wait_for(Duration::from_secs(10), || {
            fs::read_to_string(&log).is_ok_and(|s| s.contains("FORGE_WATCH_EDIT"))
        }) {
            return Err(format!(
                "compiler did not receive external edit:\n{}",
                fs::read_to_string(&log)?
            )
            .into());
        }
        #[cfg(target_os = "linux")]
        {
            let program = executable().ok_or("watched application disappeared")?;
            let journal = program
                .ancestors()
                .nth(3)
                .unwrap()
                .join("ActionJournal.jsonl");
            fs::write(
                &source,
                "extern \"C\" int missing_watch_symbol();\nextern \"C\" int version() { return missing_watch_symbol(); }\n",
            )?;
            if !wait_for(Duration::from_secs(10), || {
                fs::read_to_string(&log).is_ok_and(|s| s.contains("missing_watch_symbol"))
                    && !journal.exists()
            }) {
                return Err(format!(
                    "link failure was not observed:\n{}",
                    fs::read_to_string(&log)?
                )
                .into());
            }
            if !runs(11) {
                return Err("failed relink removed the working shared library".into());
            }
        }
        let library = executable()
            .ok_or("watched application disappeared")?
            .with_file_name(format!(
                "{}External{}",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX
            ));
        let published = || library.metadata().and_then(|metadata| metadata.modified());
        let previous = published()?;
        forge::ninja::write_changed(&source, revision(22).as_bytes())?;
        // Running the old probe during relink can lock its DLL on Windows.
        if !wait_for(Duration::from_secs(15), || {
            published().is_ok_and(|modified| modified != previous)
        }) || !wait_for(Duration::from_secs(5), || runs(22))
        {
            return Err(format!(
                "shared library did not refresh after correction:\n{}",
                fs::read_to_string(&log)?
            )
            .into());
        }
        Ok(())
    })();
    watcher.kill()?;
    watcher.wait()?;
    result
}
