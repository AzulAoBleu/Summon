//! Finding apps to bind: Start Menu shortcuts + Store apps (via PowerShell) and
//! loose .exe files in folders the user picks.

use std::path::Path;

use serde::Deserialize;

use crate::config::{AppEntry, Kind};

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub kind: Kind,
    pub target: String,
    pub args: String,
}

impl Found {
    pub fn label(&self) -> String {
        let tag = match self.kind {
            Kind::Exe => "app",
            Kind::Store => "store",
            Kind::Url => "url",
        };
        format!("{}   ({})", self.name, tag)
    }

    pub fn into_entry(&self) -> AppEntry {
        AppEntry::new(&self.name, self.kind, &self.target, &self.args)
    }
}

#[derive(Deserialize)]
struct Raw {
    name: Option<String>,
    kind: Option<String>,
    target: Option<String>,
    args: Option<String>,
}

/// Parse the JSON printed by the PowerShell scan script. PowerShell prints a bare object
/// (not an array) when there is exactly one result, so accept both.
pub fn parse_scan_json(text: &str) -> Vec<Found> {
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Vec::new();
    }
    let raws: Vec<Raw> = if text.starts_with('[') {
        serde_json::from_str(text).unwrap_or_default()
    } else {
        serde_json::from_str::<Raw>(text).map(|r| vec![r]).unwrap_or_default()
    };

    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Found> = Vec::new();
    for r in raws {
        let name = r.name.unwrap_or_default().trim().to_string();
        let target = r.target.unwrap_or_default().trim().to_string();
        if name.is_empty() || target.is_empty() {
            continue;
        }
        let lname = name.to_lowercase();
        if lname.contains("uninstall") {
            continue;
        }
        let kind = if r.kind.as_deref() == Some("store") { Kind::Store } else { Kind::Exe };
        if !seen.insert((lname, target.to_lowercase())) {
            continue;
        }
        out.push(Found { name, kind, target, args: r.args.unwrap_or_default() });
    }
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

#[cfg(windows)]
const SCAN_SCRIPT: &str = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$out = @()
$sh = New-Object -ComObject WScript.Shell
$dirs = @(
  (Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs'),
  (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs')
)
foreach ($d in $dirs) {
  Get-ChildItem -Path $d -Filter *.lnk -Recurse | ForEach-Object {
    $l = $sh.CreateShortcut($_.FullName)
    if ($l.TargetPath -and $l.TargetPath -like '*.exe') {
      $out += [pscustomobject]@{ kind = 'exe'; name = [string]$_.BaseName; target = [string]$l.TargetPath; args = [string]$l.Arguments }
    }
  }
}
Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object {
  $out += [pscustomobject]@{ kind = 'store'; name = [string]$_.Name; target = [string]$_.AppID; args = '' }
}
$out | ConvertTo-Json -Compress
"#;

/// Scan Start Menu shortcuts and Microsoft Store apps. Takes a second or two.
pub fn scan_start_menu() -> Result<Vec<Found>, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCAN_SCRIPT])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Could not run PowerShell: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        Ok(parse_scan_json(&text))
    }
    #[cfg(not(windows))]
    {
        Err("App scanning only works on Windows.".into())
    }
}

/// Find .exe files in a folder (and subfolders, up to `depth` levels).
pub fn scan_folder(dir: &Path, depth: u32) -> Vec<Found> {
    let mut out = Vec::new();
    walk(dir, depth, &mut out);
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<Found>) {
    if out.len() >= 2000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                walk(&path, depth - 1, out);
            }
            continue;
        }
        let is_exe = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        if !is_exe {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        if stem.is_empty() || stem.to_lowercase().starts_with("unins") {
            continue;
        }
        out.push(Found {
            name: stem,
            kind: Kind::Exe,
            target: path.to_string_lossy().into_owned(),
            args: String::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_array_and_single_object() {
        let arr = r#"[{"kind":"exe","name":"Notepad","target":"C:\\w\\notepad.exe","args":""},
                      {"kind":"store","name":"Calculator","target":"MS.Calc_8we!App","args":""},
                      {"kind":"exe","name":"Uninstall Foo","target":"C:\\u.exe","args":""},
                      {"kind":"exe","name":"notepad","target":"C:\\w\\NOTEPAD.EXE","args":null}]"#;
        let found = parse_scan_json(arr);
        assert_eq!(found.len(), 2, "uninstallers and duplicates are dropped");
        assert_eq!(found[0].name, "Calculator");
        assert_eq!(found[0].kind, Kind::Store);

        let one = r#"{"kind":"exe","name":"Only","target":"C:\\only.exe","args":""}"#;
        assert_eq!(parse_scan_json(one).len(), 1);
        assert!(parse_scan_json("").is_empty());
        assert!(parse_scan_json("\u{feff}[]").is_empty());
    }

    #[test]
    fn folder_scan_finds_exes() {
        let dir = std::env::temp_dir().join(format!("summon-scan-{}", crate::config::new_id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.exe"), b"").unwrap();
        std::fs::write(dir.join("unins000.exe"), b"").unwrap();
        std::fs::write(dir.join("readme.txt"), b"").unwrap();
        std::fs::write(dir.join("sub").join("b.EXE"), b"").unwrap();
        let found = scan_folder(&dir, 2);
        let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert_eq!(scan_folder(&dir, 0).len(), 1, "depth 0 does not descend");
        let _ = std::fs::remove_dir_all(dir);
    }
}
