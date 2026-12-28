//! Puts the mod in the Herdr app's home and its block in the shown layout.

use std::{
    env,
    error::Error,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread::sleep,
    time::Duration,
};

use serde_json::{Value, json};

use crate::layout::{self, MOD};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const FILES: [(&str, &str); 7] = [
    ("card.js", include_str!("../mods/koostik-stats/card.js")),
    ("chevron-down.svg", include_str!("../mods/koostik-stats/chevron-down.svg")),
    ("chevron-right.svg", include_str!("../mods/koostik-stats/chevron-right.svg")),
    ("labels.js", include_str!("../mods/koostik-stats/labels.js")),
    ("main.js", include_str!("../mods/koostik-stats/main.js")),
    ("mod.json", include_str!("../mods/koostik-stats/mod.json")),
    ("pulse.svg", include_str!("../mods/koostik-stats/pulse.svg")),
];
/// What `main.js` runs on Windows. Elsewhere `EXE` is written in its place.
const WINDOWS_EXE: &str = "herdr-stats.exe";
const EXE: &str = if cfg!(windows) { WINDOWS_EXE } else { "herdr-stats" };
/// Herdr rewrites these on every start, so they are cloned rather than edited.
const SHIPPED: [&str; 3] = ["main", "terminals", "win98"];

pub fn install() -> Result<()> {
    let app = App::find()?;
    let shown = app.shown_layout()?;

    // Everything that can be refused is checked before anything is written.
    let target = if SHIPPED.contains(&shown.as_str()) { format!("{shown}-stats") } else { shown.clone() };
    let source = if app.layout_file(&target).exists() { &target } else { &shown };
    let mut tree = read_json(&app.layout_file(source))?;
    let present = layout::contains(&tree);
    if !present && !layout::insert(&mut tree) {
        return Err(format!("The \"{source}\" layout has no sidebar to put the bars in. Switch to the Herdr layout and try again.").into());
    }

    let folder = app.mod_folder();
    fs::create_dir_all(&folder)?;
    let exe = env::current_exe()?;
    let installed = folder.join(EXE);
    if fs::canonicalize(&exe)? != fs::canonicalize(&installed).unwrap_or_default() {
        // The mod runs the installed copy for a second at a time. Windows locks it meanwhile, and macOS kills
        // a program whose file is written over, so a new one takes its place.
        let new = folder.join(format!("{EXE}.new"));
        fs::copy(&exe, &new)?;
        retry(|| fs::rename(&new, &installed))?;
    }
    for (name, text) in FILES {
        fs::write(folder.join(name), text.replace(WINDOWS_EXE, EXE))?;
    }

    if target != shown {
        if app.layout_file(&target).exists() {
            app.run("layout.switch", json!({ "name": target }))?;
        } else {
            app.run("layout.clone", json!({ "name": shown, "as": target }))?;
        }
        app.wait_for_layout(&target)?;
    }
    if !present {
        // Read again: a fresh clone also records where it came from.
        let file = app.layout_file(&target);
        let mut tree = read_json(&file)?;
        layout::insert(&mut tree);
        write_json(&file, &tree)?;
    }
    // `herdr-app check` needs a desktop, which a terminal inside Herdr may not have. The window says how it went.
    sleep(Duration::from_secs(3));
    for error in app.status()?["errors"].as_array().into_iter().flatten().map(Value::to_string) {
        if error.contains(MOD) {
            return Err(format!("Installed, but Herdr reports: {error}").into());
        }
    }
    println!("Installed in the \"{target}\" layout.");
    if target != shown {
        println!("Your \"{shown}\" layout is unchanged; ctrl-shift-l switches between layouts.");
    }
    Ok(())
}

pub fn uninstall() -> Result<()> {
    uninstall_from(&app_home()?)
}

fn uninstall_from(home: &Path) -> Result<()> {
    let layouts = match fs::read_dir(home.join("layouts")) {
        Ok(entries) => entries.collect::<io::Result<Vec<_>>>()?,
        // A server without the app has only the program.
        Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    for entry in layouts {
        let file = entry.path();
        if file.extension() != Some(OsStr::new("json")) {
            continue;
        }
        // Someone else's broken layout shouldn't stop this.
        let Ok(mut tree) = read_json(&file) else { continue };
        if layout::remove(&mut tree) {
            write_json(&file, &tree)?;
            println!("Removed from {}", file.display());
        }
    }
    let folder = home.join("mods").join(MOD);
    if folder.exists() {
        retry(|| fs::remove_dir_all(&folder))
            .map_err(|e| format!("Could not delete {}: {e}. Run uninstall from another copy of {EXE}.", folder.display()))?;
        println!("Deleted {}", folder.display());
    }
    Ok(())
}

/// The running Herdr app, driven through its own command line.
struct App {
    bin: PathBuf,
    home: PathBuf,
}

impl App {
    fn find() -> Result<Self> {
        // Where Herdr's own installers put it.
        let home = env::home_dir().unwrap_or_default();
        let usual = if cfg!(windows) {
            let programs = env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
            vec![programs.join(r"Programs\herdr-app\herdr-app.exe")]
        } else if cfg!(target_os = "macos") {
            let app = "Applications/Herdr.app/Contents/MacOS/Herdr";
            vec![home.join(".local/bin/herdr-app"), home.join(app), Path::new("/").join(app)]
        } else {
            vec![home.join(".local/bin/herdr-app")]
        };
        let bin = env::var_os("HERDR_APP_BIN")
            .map(PathBuf::from)
            .or_else(|| usual.into_iter().find(|p| p.is_absolute() && p.exists()))
            .unwrap_or_else(|| format!("herdr-app{}", env::consts::EXE_SUFFIX).into());
        Ok(Self { bin, home: app_home()? })
    }

    fn layout_file(&self, name: &str) -> PathBuf {
        self.home.join("layouts").join(format!("{name}.json"))
    }

    fn mod_folder(&self) -> PathBuf {
        self.home.join("mods").join(MOD)
    }

    fn call<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Result<String> {
        let out = Command::new(&self.bin)
            .args(args)
            .output()
            .map_err(|e| format!("Could not run {}: {e}. Is the Herdr app installed?", self.bin.display()))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            return Err(format!("{}{}", stdout, String::from_utf8_lossy(&out.stderr)).trim().into());
        }
        Ok(stdout)
    }

    fn run(&self, command: &str, args: Value) -> Result<()> {
        self.call(["do", command, &args.to_string()]).map(drop)
    }

    fn status(&self) -> Result<Value> {
        let status = self.call(["status"]).map_err(|e| format!("Open the Herdr app first. ({e})"))?;
        Ok(serde_json::from_str(&status)?)
    }

    fn shown_layout(&self) -> Result<String> {
        Ok(self.status()?["layout"].as_str().ok_or("herdr-app status did not name a layout")?.into())
    }

    fn wait_for_layout(&self, name: &str) -> Result<()> {
        for _ in 0..50 {
            if self.shown_layout()? == name {
                return Ok(());
            }
            sleep(Duration::from_millis(100));
        }
        Err(format!("Herdr did not switch to the \"{name}\" layout").into())
    }
}

/// The same lookup as the app's own.
fn app_home() -> Result<PathBuf> {
    let var = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(home) = var("HERDR_APP_HOME") {
        return Ok(home);
    }
    let config = var("XDG_CONFIG_HOME").or_else(|| Some(env::home_dir()?.join(".config")));
    Ok(config.ok_or("Could not find your home folder")?.join("herdr-app"))
}

fn read_json(file: &Path) -> Result<Value> {
    let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?)
}

/// Replaces the file in one step, since the app reloads layouts as they change.
fn write_json(file: &Path, value: &Value) -> Result<()> {
    let temp = file.with_extension("json.koostik-tmp");
    fs::write(&temp, serde_json::to_string_pretty(value)? + "\n")?;
    fs::rename(&temp, file)?;
    Ok(())
}

fn retry(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..50 {
        if action().is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    action()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_works_with_and_without_layouts() {
        let home = env::temp_dir().join(format!("herdr-stats-uninstall-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let folder = home.join("mods").join(MOD);
        let install = || {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(EXE), "").unwrap();
        };

        // As on a server without the app.
        install();
        uninstall_from(&home).unwrap();
        assert!(!folder.exists());

        install();
        let file = home.join("layouts").join("mine.json");
        fs::create_dir_all(home.join("layouts")).unwrap();
        write_json(&file, &json!({ "children": [{ "id": "work" }, { "content": { "mod": MOD } }] })).unwrap();
        uninstall_from(&home).unwrap();
        assert!(!folder.exists());
        assert_eq!(read_json(&file).unwrap(), json!({ "children": [{ "id": "work" }] }));

        fs::remove_dir_all(&home).unwrap();
    }
}
