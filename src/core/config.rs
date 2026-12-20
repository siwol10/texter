//! 설정 파일 (PLAN.md §5.8).
//!
//! - 위치: Windows `%APPDATA%\texter\config.toml`, macOS `~/Library/Application Support/texter/config.toml`
//! - 파일이 없으면 기본값. 손상됐으면 `config.bak` 으로 옮겨 두고 기본값으로 시작.
//! - 저장은 임시 파일에 쓴 뒤 바꿔치기 (도중에 꺼져도 파일이 깨지지 않게).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::anim::SpeedParams;

pub const FILE_NAME: &str = "config.toml";
const BACKUP_NAME: &str = "config.bak";
/// 2: 확인 B 피드백으로 속도 기본값 변경 (5타/초 · 0.5~3배 → 2.5타/초 · 1~6배).
const CURRENT_VERSION: u32 = 2;

/// 최소 · 최대 재생 배율로 쓸 수 있는 범위 (설정 창 고급 설정과 같다).
/// 확인 B 에서 기본 속도를 2배로 올리면서 넓힘 (0.1~1 → 0.1~3, 1~6 → 1~10).
pub const MIN_MULT_RANGE: std::ops::RangeInclusive<f64> = 0.1..=3.0;
pub const MAX_MULT_RANGE: std::ops::RangeInclusive<f64> = 1.0..=10.0;

/// 크기 배율 범위 (%) — 설정 창 슬라이더와 같다.
pub const SCALE_MIN: u32 = 25;
pub const SCALE_MAX: u32 = 300;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    /// 설정 폴더 안에 복사해 둔 캐릭터 파일 이름 (예: `character.gif`). 없으면 첫 실행 상태.
    pub character: Option<String>,
    /// 사용자가 고른 원래 파일 이름 (설정 창 표시용).
    pub character_name: Option<String>,
    /// 원본 대비 표시 크기 (%).
    pub scale_percent: u32,
    /// 캐릭터 창 왼쪽 위 화면 좌표. 없으면 주 모니터 오른쪽 아래.
    pub position: Option<Position>,
    pub base_rate: f64,
    pub min_mult: f64,
    pub max_mult: f64,
    pub autostart: bool,
    pub paused: bool,
    pub locked: bool,
    pub hidden: bool,
    /// 마우스 왼쪽 · 오른쪽 클릭에도 반응 (결정 #35~38). 이전 버전 설정 파일에는 없으므로 꺼짐.
    pub mouse_clicks: bool,
    /// 설정 창 왼쪽 위 화면 좌표 (마지막 위치 기억).
    pub settings_position: Option<Position>,
}

impl Default for Config {
    fn default() -> Self {
        let speed = SpeedParams::default();
        Self {
            version: CURRENT_VERSION,
            character: None,
            character_name: None,
            scale_percent: 100,
            position: None,
            base_rate: speed.base_rate,
            min_mult: speed.min_mult,
            max_mult: speed.max_mult,
            autostart: false,
            paused: false,
            locked: false,
            hidden: false,
            mouse_clicks: false,
            settings_position: None,
        }
    }
}

impl Config {
    /// 범위를 벗어난 값을 고친다 (손으로 편집했거나 이전 버전에서 온 파일).
    pub fn sanitized(mut self) -> Self {
        let d = Config::default();
        // 버전 1 에서 기본값을 그대로 쓰던 경우 새 기본값으로 옮긴다 (직접 바꾼 값은 유지)
        if self.version < 2 && (self.base_rate, self.min_mult, self.max_mult) == (5.0, 0.5, 3.0) {
            self.base_rate = d.base_rate;
            self.min_mult = d.min_mult;
            self.max_mult = d.max_mult;
        }
        self.version = CURRENT_VERSION;
        self.scale_percent = self.scale_percent.clamp(SCALE_MIN, SCALE_MAX);
        if !(2.0..=10.0).contains(&self.base_rate) {
            self.base_rate = d.base_rate;
        }
        if !MIN_MULT_RANGE.contains(&self.min_mult) {
            self.min_mult = d.min_mult;
        }
        if !MAX_MULT_RANGE.contains(&self.max_mult) {
            self.max_mult = d.max_mult;
        }
        if self.min_mult >= self.max_mult {
            self.min_mult = d.min_mult;
            self.max_mult = d.max_mult;
        }
        if let Some(name) = &self.character {
            // 설정 폴더 안의 파일 이름만 허용 (경로 조작 방지)
            let ok =
                !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != "..";
            if !ok {
                self.character = None;
            }
        }
        self
    }

    pub fn speed(&self) -> SpeedParams {
        SpeedParams {
            base_rate: self.base_rate,
            min_mult: self.min_mult,
            max_mult: self.max_mult,
        }
    }
}

/// 불러온 결과에 덧붙는 정보.
#[derive(Debug, PartialEq)]
pub enum LoadNote {
    Loaded,
    /// 파일이 없었음 (처음 실행).
    Missing,
    /// 파일이 손상돼서 백업으로 옮기고 기본값으로 시작함.
    Corrupt {
        backup: Option<PathBuf>,
    },
}

/// 설정 폴더. Windows `%APPDATA%\texter`, macOS `~/Library/Application Support/texter`.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("texter"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("texter")
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("texter"))
    }
}

pub fn load(dir: &Path) -> (Config, LoadNote) {
    let path = dir.join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return (Config::default(), LoadNote::Missing)
        }
        Err(_) => return corrupt(dir, &path),
    };
    match toml::from_str::<Config>(&text) {
        Ok(c) => (c.sanitized(), LoadNote::Loaded),
        Err(_) => corrupt(dir, &path),
    }
}

fn corrupt(dir: &Path, path: &Path) -> (Config, LoadNote) {
    let backup = dir.join(BACKUP_NAME);
    let backup = fs::rename(path, &backup).ok().map(|_| backup);
    (Config::default(), LoadNote::Corrupt { backup })
}

pub fn save(dir: &Path, cfg: &Config) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let text = toml::to_string_pretty(cfg).map_err(io::Error::other)?;
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, dir.join(FILE_NAME))
}

/// 캐릭터 파일을 설정 폴더에 `character.<확장자>` 로 복사한다 (원본을 옮기거나 지워도 유지).
/// 이전 캐릭터 파일은 지운다. 설정에 넣을 파일 이름을 돌려준다.
pub fn install_character(dir: &Path, bytes: &[u8], extension: &str) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    let name = format!("character.{extension}");
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, dir.join(&name))?;
    for entry in fs::read_dir(dir)?.flatten() {
        let file = entry.file_name();
        if let Some(n) = file.to_str() {
            if n.starts_with("character.") && n != name {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("texter-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn missing_file_gives_defaults() {
        let d = temp_dir("missing");
        assert_eq!(load(&d), (Config::default(), LoadNote::Missing));
    }

    #[test]
    fn save_and_load_round_trip() {
        let d = temp_dir("roundtrip");
        let cfg = Config {
            character: Some("character.gif".into()),
            scale_percent: 150,
            position: Some(Position { x: -1200, y: 640 }),
            base_rate: 6.5,
            locked: true,
            mouse_clicks: true,
            ..Config::default()
        };
        save(&d, &cfg).unwrap();
        assert_eq!(load(&d), (cfg, LoadNote::Loaded));
        assert!(!d.join("config.toml.tmp").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn corrupt_file_is_backed_up() {
        let d = temp_dir("corrupt");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(FILE_NAME), "scale_percent = [이상한 값").unwrap();
        let (cfg, note) = load(&d);
        assert_eq!(cfg, Config::default());
        assert_eq!(
            note,
            LoadNote::Corrupt {
                backup: Some(d.join(BACKUP_NAME))
            }
        );
        assert!(d.join(BACKUP_NAME).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn partial_file_fills_in_defaults() {
        let d = temp_dir("partial");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(FILE_NAME), "scale_percent = 80\n").unwrap();
        let (cfg, _) = load(&d);
        assert_eq!(cfg.scale_percent, 80);
        assert_eq!(cfg.base_rate, 2.5);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn v1_0_file_without_mouse_clicks_keeps_it_off() {
        // v1.0 이 저장한 설정 파일에는 mouse_clicks 가 없다
        let d = temp_dir("mouse");
        fs::create_dir_all(&d).unwrap();
        fs::write(
            d.join(FILE_NAME),
            "version = 2\nbase_rate = 3.0\nmin_mult = 1.0\nmax_mult = 6.0\npaused = false\n",
        )
        .unwrap();
        let (cfg, note) = load(&d);
        assert_eq!(note, LoadNote::Loaded);
        assert!(!cfg.mouse_clicks);
        assert_eq!(cfg.base_rate, 3.0);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn install_character_replaces_previous_file() {
        let d = temp_dir("install");
        assert_eq!(
            install_character(&d, b"gif", "gif").unwrap(),
            "character.gif"
        );
        assert_eq!(
            install_character(&d, b"png", "png").unwrap(),
            "character.png"
        );
        assert!(!d.join("character.gif").exists());
        assert_eq!(fs::read(d.join("character.png")).unwrap(), b"png");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn version_1_default_speed_is_migrated() {
        let d = temp_dir("migrate");
        fs::create_dir_all(&d).unwrap();
        let v1 = "version = 1\nbase_rate = 5.0\nmin_mult = 0.5\nmax_mult = 3.0\n";
        fs::write(d.join(FILE_NAME), v1).unwrap();
        let (cfg, _) = load(&d);
        assert_eq!((cfg.base_rate, cfg.min_mult, cfg.max_mult), (2.5, 1.0, 6.0));
        assert_eq!(cfg.version, 2);
        // 직접 바꾼 값은 그대로
        fs::write(d.join(FILE_NAME), "version = 1\nbase_rate = 7.0\n").unwrap();
        assert_eq!(load(&d).0.base_rate, 7.0);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn out_of_range_values_are_fixed() {
        let c = Config {
            scale_percent: 5000,
            base_rate: 0.0,
            min_mult: 2.0,
            max_mult: 1.5, // 둘 다 범위 안이지만 최소 ≥ 최대
            character: Some("../../etc/passwd".into()),
            ..Config::default()
        }
        .sanitized();
        assert_eq!(c.scale_percent, SCALE_MAX);
        assert_eq!(c.base_rate, 2.5);
        assert!(c.min_mult < c.max_mult);
        assert_eq!(c.character, None);
    }
}
