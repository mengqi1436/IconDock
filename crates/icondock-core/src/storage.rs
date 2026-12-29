//! 设置与布局文件的读写。
//!
//! 文件不存在返回默认值；损坏或版本太新时先备份成 `.bak`（已有 `.bak` 则写 `.bak2`）
//! 再返回默认值。写入先写临时文件再改名，避免中途断电留下半个文件。

use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::model::{Layout, Settings, LATEST_SCHEMA_VERSION};

pub const SETTINGS_FILE: &str = "settings.json";
pub const LAYOUT_FILE: &str = "layout.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome<T> {
    Loaded(T),
    /// 原文件已备份到 `backup`，`value` 是恢复后的默认值。
    Recovered {
        value: T,
        backup: PathBuf,
    },
}

impl<T> LoadOutcome<T> {
    pub fn into_value(self) -> T {
        match self {
            LoadOutcome::Loaded(value) => value,
            LoadOutcome::Recovered { value, .. } => value,
        }
    }

    pub fn as_parts(&self) -> (&T, Option<&Path>) {
        match self {
            LoadOutcome::Loaded(value) => (value, None),
            LoadOutcome::Recovered { value, backup } => (value, Some(backup.as_path())),
        }
    }
}

impl<T: fmt::Display> fmt::Display for LoadOutcome<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadOutcome::Loaded(value) => value.fmt(f),
            LoadOutcome::Recovered { value, .. } => write!(f, "{value}（已恢复默认）"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("读取 {path} 失败：{source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("写入 {path} 失败：{source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("备份损坏文件到 {path} 失败：{source}")]
    Backup {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON 序列化失败：{0}")]
    Serialize(#[from] serde_json::Error),
}

pub fn load_settings(dir: &Path) -> Result<LoadOutcome<Settings>, StorageError> {
    load_typed(&dir.join(SETTINGS_FILE))
}

pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), StorageError> {
    write_json(&dir.join(SETTINGS_FILE), settings)
}

pub fn load_layout(dir: &Path) -> Result<LoadOutcome<Layout>, StorageError> {
    load_typed(&dir.join(LAYOUT_FILE))
}

pub fn save_layout(dir: &Path, layout: &Layout) -> Result<(), StorageError> {
    write_json(&dir.join(LAYOUT_FILE), layout)
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), StorageError> {
    let json = serde_json::to_string_pretty(value)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json).map_err(|source| StorageError::Write {
        path: tmp.clone(),
        source,
    })?;
    std::fs::rename(&tmp, path).map_err(|source| StorageError::Write {
        path: path.to_owned(),
        source,
    })
}

fn load_typed<T: DeserializeOwned + Default>(path: &Path) -> Result<LoadOutcome<T>, StorageError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LoadOutcome::Loaded(T::default()));
        }
        Err(source) => {
            return Err(StorageError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };

    match parse_and_migrate::<T>(&text) {
        Ok(value) => Ok(LoadOutcome::Loaded(value)),
        Err(()) => {
            let backup = backup_path(path);
            std::fs::rename(path, &backup).map_err(|source| StorageError::Backup {
                path: backup.clone(),
                source,
            })?;
            Ok(LoadOutcome::Recovered {
                value: T::default(),
                backup,
            })
        }
    }
}

/// 已有 `.bak` 时改用 `.bak2`，别把上一份好备份冲掉。
fn backup_path(path: &Path) -> PathBuf {
    let with_suffix = |suffix: &str| {
        let mut name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(suffix);
        path.with_file_name(name)
    };
    let first = with_suffix(".bak");
    if first.exists() {
        with_suffix(".bak2")
    } else {
        first
    }
}

fn parse_and_migrate<T: DeserializeOwned>(text: &str) -> Result<T, ()> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| ())?;
    let migrated = migrate_value(value)?;
    serde_json::from_value(migrated).map_err(|_| ())
}

type MigrationStep = fn(serde_json::Value) -> Result<serde_json::Value, ()>;

/// 第 n 项负责从版本 n+1 迁到 n+2，长度必须等于 `LATEST_SCHEMA_VERSION - 1`。
static MIGRATIONS: &[MigrationStep] = &[];

fn migrate_value(value: serde_json::Value) -> Result<serde_json::Value, ()> {
    migrate_with(value, MIGRATIONS, LATEST_SCHEMA_VERSION)
}

fn migrate_with(
    mut value: serde_json::Value,
    table: &[MigrationStep],
    latest: u32,
) -> Result<serde_json::Value, ()> {
    let mut current = u32::try_from(
        value
            .get("schema_version")
            .and_then(|v| v.as_u64())
            .ok_or(())?,
    )
    .map_err(|_| ())?;
    while current < latest {
        // 版本 0 从未发布，checked_sub 挡住下溢后乱取迁移步骤
        let index = usize::try_from(current.checked_sub(1).ok_or(())?).map_err(|_| ())?;
        let step = table.get(index).ok_or(())?;
        value = step(value)?;
        current += 1;
    }
    if current == latest {
        Ok(value)
    } else {
        // 老程序读不懂新格式，宁可恢复默认也不能读一半弄坏数据
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Panel, TabBarPos};

    fn tmp_dir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("创建临时目录不应失败");
        let path = dir.path().to_path_buf();
        (dir, path)
    }

    #[test]
    fn missing_files_return_defaults_as_loaded() {
        let (_guard, dir) = tmp_dir();
        let settings = load_settings(&dir).expect("读取不应失败");
        assert_eq!(settings, LoadOutcome::Loaded(Settings::default()));

        let layout = load_layout(&dir).expect("读取不应失败");
        assert_eq!(layout, LoadOutcome::Loaded(Layout::default()));
    }

    #[test]
    fn save_and_load_round_trip_both_files() {
        let (_guard, dir) = tmp_dir();
        let mut layout = Layout::default();
        layout.tabs.push(crate::model::Tab {
            id: "tab-1".to_owned(),
            name: "常用".to_owned(),
            entries: Vec::new(),
        });
        layout.panel = Panel {
            tab_bar: TabBarPos::Left,
            icon_size: 48,
        };
        save_layout(&dir, &layout).expect("写入不应失败");
        assert!(dir.join(LAYOUT_FILE).exists(), "目标文件应已生成");
        assert!(!dir.join("layout.tmp").exists(), "临时文件应已改名消失");
        assert_eq!(
            load_layout(&dir).expect("读取不应失败"),
            LoadOutcome::Loaded(layout)
        );

        let settings = Settings {
            icon_size: 96,
            language: crate::model::Language::En,
            ..Settings::default()
        };
        save_settings(&dir, &settings).expect("写入不应失败");
        assert_eq!(
            load_settings(&dir).expect("读取不应失败"),
            LoadOutcome::Loaded(settings)
        );
    }

    #[test]
    fn write_json_replaces_an_existing_file() {
        let (guard, dir) = tmp_dir();
        let path = dir.join("data.json");
        write_json(&path, &serde_json::json!({ "v": 1 })).expect("首次写入不应失败");
        write_json(&path, &serde_json::json!({ "v": 2 })).expect("覆盖写入不应失败");
        let text = std::fs::read_to_string(&path).expect("读取不应失败");
        let value: serde_json::Value = serde_json::from_str(&text).expect("解析不应失败");
        assert_eq!(value["v"], 2);
        drop(guard);
    }

    #[test]
    fn corrupted_file_is_backed_up_and_defaults_returned() {
        let (_guard, dir) = tmp_dir();
        let broken = "{ 这不是合法的 JSON";
        std::fs::write(dir.join(LAYOUT_FILE), broken).expect("写入不应失败");

        let outcome = load_layout(&dir).expect("读取不应失败");
        let (value, backup) = outcome.as_parts();
        assert_eq!(*value, Layout::default());
        let backup = backup.expect("损坏文件应产生备份");
        assert_eq!(backup, dir.join("layout.json.bak"));
        let backed_up = std::fs::read_to_string(backup).expect("读取备份不应失败");
        assert_eq!(backed_up, broken, "备份内容应是原文件原文");
        let again = load_layout(&dir).expect("读取不应失败");
        assert_eq!(again, LoadOutcome::Loaded(Layout::default()));
    }

    #[test]
    fn future_version_is_recovered_not_loaded() {
        let (_guard, dir) = tmp_dir();
        std::fs::write(
            dir.join(SETTINGS_FILE),
            r#"{ "schema_version": 99, "icon_size": 32 }"#,
        )
        .expect("写入不应失败");
        let outcome = load_settings(&dir).expect("读取不应失败");
        let (value, backup) = outcome.as_parts();
        assert_eq!(*value, Settings::default(), "版本太新要恢复默认");
        assert!(backup.is_some(), "版本太新也要备份原文件");
    }

    #[test]
    fn unknown_older_version_is_recovered() {
        let (_guard, dir) = tmp_dir();
        std::fs::write(dir.join(LAYOUT_FILE), r#"{ "schema_version": 0 }"#).expect("写入不应失败");
        let outcome = load_layout(&dir).expect("读取不应失败");
        assert!(matches!(outcome, LoadOutcome::Recovered { .. }));

        std::fs::write(dir.join(LAYOUT_FILE), r#"{ "tabs": [] }"#).expect("写入不应失败");
        let outcome = load_layout(&dir).expect("读取不应失败");
        assert!(matches!(outcome, LoadOutcome::Recovered { .. }));
        std::fs::write(dir.join(LAYOUT_FILE), r#"{ "schema_version": "1" }"#)
            .expect("写入不应失败");
        let outcome = load_layout(&dir).expect("读取不应失败");
        assert!(matches!(outcome, LoadOutcome::Recovered { .. }));
    }

    #[test]
    fn backup_keeps_the_first_generation() {
        let (_guard, dir) = tmp_dir();
        let bak = dir.join("layout.json.bak");
        std::fs::write(&bak, "旧备份").expect("写入不应失败");
        let broken = "新损坏";
        std::fs::write(dir.join(LAYOUT_FILE), broken).expect("写入不应失败");

        let outcome = load_layout(&dir).expect("读取不应失败");
        let (_value, backup) = outcome.as_parts();
        assert_eq!(
            backup.expect("应有备份"),
            dir.join("layout.json.bak2"),
            "第一代备份还在时退到 .bak2"
        );
        let first = std::fs::read_to_string(&bak).expect("读取备份不应失败");
        assert_eq!(first, "旧备份", "已存在的第一代备份不应被覆盖");
        let second = std::fs::read_to_string(dir.join("layout.json.bak2")).expect("读取不应失败");
        assert_eq!(second, broken, "坏文件应进 .bak2");
    }

    #[test]
    fn backup_failure_is_reported() {
        let (_guard, dir) = tmp_dir();
        std::fs::create_dir(dir.join("layout.json.bak")).expect("创建目录不应失败");
        std::fs::create_dir(dir.join("layout.json.bak2")).expect("创建目录不应失败");
        std::fs::write(dir.join(LAYOUT_FILE), "损坏").expect("写入不应失败");

        let error = load_layout(&dir).expect_err("备份失败要报错");
        assert!(
            matches!(error, StorageError::Backup { .. }),
            "实际：{error}"
        );
        assert!(error.to_string().contains("备份"), "错误说明：{error}");
    }

    #[test]
    fn write_failure_when_tmp_path_is_taken() {
        let (_guard, dir) = tmp_dir();
        std::fs::create_dir(dir.join("layout.tmp")).expect("创建目录不应失败");
        let error = save_layout(&dir, &Layout::default()).expect_err("写入失败要报错");
        assert!(matches!(error, StorageError::Write { .. }), "实际：{error}");
        assert!(!dir.join(LAYOUT_FILE).exists(), "失败时不该留下目标文件");
    }

    #[test]
    fn read_error_on_a_directory() {
        let (_guard, dir) = tmp_dir();
        std::fs::create_dir(dir.join(SETTINGS_FILE)).expect("创建目录不应失败");
        let error = load_settings(&dir).expect_err("读目录要报错");
        assert!(matches!(error, StorageError::Read { .. }), "实际：{error}");
        assert!(error.to_string().contains("读取"), "错误说明：{error}");
    }

    #[test]
    fn migrate_value_passes_the_latest_version_through() {
        let value = serde_json::json!({ "schema_version": LATEST_SCHEMA_VERSION, "x": 1 });
        assert_eq!(migrate_value(value.clone()).expect("应通过"), value);

        assert!(
            migrate_value(serde_json::json!({ "schema_version": LATEST_SCHEMA_VERSION + 1 }))
                .is_err()
        );
        assert!(migrate_value(serde_json::json!({ "schema_version": -1 })).is_err());
        assert!(migrate_value(serde_json::json!({ "schema_version": u64::MAX })).is_err());
        assert!(migrate_value(serde_json::json!({})).is_err());
        assert!(migrate_value(serde_json::json!({ "schema_version": null })).is_err());
    }

    // 假迁移步骤往 marks 追加标记，用数组内容核对步骤执行顺序。

    fn push_mark(
        mut value: serde_json::Value,
        mark: &'static str,
    ) -> Result<serde_json::Value, ()> {
        value
            .as_object_mut()
            .expect("测试输入应是对象")
            .entry("marks")
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .expect("marks 应是数组")
            .push(serde_json::json!(mark));
        Ok(value)
    }

    fn fake_1_to_2(value: serde_json::Value) -> Result<serde_json::Value, ()> {
        push_mark(value, "1->2")
    }

    fn fake_2_to_3(value: serde_json::Value) -> Result<serde_json::Value, ()> {
        push_mark(value, "2->3")
    }

    #[test]
    fn migrate_with_runs_the_step_for_a_version_one_file() {
        let value = serde_json::json!({ "schema_version": 1 });
        let migrated = migrate_with(value, &[fake_1_to_2], 2).expect("v1 应迁到 v2");
        assert_eq!(
            migrated["marks"],
            serde_json::json!(["1->2"]),
            "1→2 的步骤应执行过：{migrated}"
        );
    }

    #[test]
    fn migrate_with_rejects_version_zero() {
        let value = serde_json::json!({ "schema_version": 0 });
        assert!(migrate_with(value, &[fake_1_to_2], 2).is_err());
    }

    #[test]
    fn migrate_with_runs_the_steps_in_order() {
        let value = serde_json::json!({ "schema_version": 1 });
        let migrated =
            migrate_with(value, &[fake_1_to_2, fake_2_to_3], 3).expect("v1 应逐级迁到 v3");
        assert_eq!(
            migrated["marks"],
            serde_json::json!(["1->2", "2->3"]),
            "两个步骤应按先后顺序执行：{migrated}"
        );
    }

    #[test]
    fn migrate_with_synthetic_table_matches_step_index_model() {
        // 当前生产迁移表为空，普通测试进不了循环，用假表锁住下标规则。
        fn step_a(value: serde_json::Value) -> Result<serde_json::Value, ()> {
            push_mark(value, "1->2")
        }
        fn step_b(value: serde_json::Value) -> Result<serde_json::Value, ()> {
            push_mark(value, "2->3")
        }
        fn step_c(value: serde_json::Value) -> Result<serde_json::Value, ()> {
            push_mark(value, "3->4")
        }
        let table = [step_a, step_b, step_c];
        let mut state = 0x57AD_4E9Eu64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        let mut ok_versions = 0usize;
        for _ in 0..500 {
            let latest = next() % 5 + 1;
            let raw = [0u64, 1, 2, 3, 4, 5, 99, u64::MAX][(next() % 8) as usize];
            let value = serde_json::json!({ "schema_version": raw });
            let res = migrate_with(value, &table, latest as u32);
            let should_ok =
                raw >= 1 && raw <= latest && (raw == latest || latest <= table.len() as u64 + 1);
            assert_eq!(res.is_ok(), should_ok, "raw={raw} latest={latest} 结果不符");
            if let Ok(out) = res {
                ok_versions += 1;
                let steps: Vec<String> =
                    (raw..latest).map(|v| format!("{}->{}", v, v + 1)).collect();
                let expected: Vec<&str> = steps.iter().map(String::as_str).collect();
                if raw == latest {
                    assert_eq!(
                        out["marks"],
                        serde_json::Value::Null,
                        "已最新时不得调用任何 step"
                    );
                } else {
                    assert_eq!(
                        out["marks"],
                        serde_json::json!(expected),
                        "按 current-1 顺序执行步骤"
                    );
                }
            }
        }
        assert!(ok_versions > 100, "合法迁移分支须充分命中：{ok_versions}");
        for bad in [
            serde_json::json!({}),
            serde_json::json!({ "schema_version": "1" }),
            serde_json::json!({ "schema_version": -1 }),
            serde_json::json!({ "schema_version": 1.5 }),
            serde_json::json!({ "schema_version": 1u64 << 40 }),
        ] {
            assert!(migrate_with(bad, &table, 4).is_err());
        }
    }

    #[test]
    fn migrate_with_rejects_a_table_missing_a_step() {
        let value = serde_json::json!({ "schema_version": 1 });
        assert!(migrate_with(value, &[fake_1_to_2], 3).is_err());
    }

    /// 直接检查真实迁移表：升版本号却漏写迁移步骤时让测试报错，别让用户旧配置被当成损坏文件。

    #[test]
    fn migration_table_length_matches_the_latest_version() {
        assert_eq!(
            MIGRATIONS.len(),
            (LATEST_SCHEMA_VERSION - 1) as usize,
            "迁移表有 {} 项，但最新版本是 {LATEST_SCHEMA_VERSION}：每两个相邻版本之间都要有一步",
            MIGRATIONS.len()
        );
    }

    #[test]
    fn the_first_published_version_always_migrates_to_the_latest() {
        let value = serde_json::json!({ "schema_version": 1 });
        assert!(
            migrate_value(value).is_ok(),
            "最低发布版本（1）的文件经真实的迁移表升不到最新版本"
        );
    }

    #[test]
    fn recovered_outcome_display_mentions_recovery() {
        let outcome: LoadOutcome<u32> = LoadOutcome::Recovered {
            value: 7,
            backup: PathBuf::from("x.bak"),
        };
        assert!(
            outcome.to_string().contains("已恢复默认"),
            "显示：{outcome}"
        );
        assert_eq!(outcome.into_value(), 7);
    }
}
