//! 设置与布局文件的读写：`settings.json` 与 `layout.json`。
//!
//! 读取规则（见方案 6.2 与 4.12）：
//! - 文件不存在返回默认值（首次使用）。
//! - 解析失败或 `schema_version` 无法处理时，把原文件改名为 `.bak`（第一代备份
//!   已存在则写 `.bak2`，旧 `.bak2` 被覆盖，保留两代），返回默认值，
//!   并用 [`LoadOutcome::Recovered`] 告诉调用方"已从损坏恢复"。
//! - 版本比最新版还新视为无法处理：老程序读不懂新格式，宁可恢复默认也不读一半。
//!
//! 写入规则：先写同目录的临时文件，再改名覆盖目标，避免写一半断电损坏配置。

use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::model::{Layout, Settings, LATEST_SCHEMA_VERSION};

/// 数据目录里的文件名。
pub const SETTINGS_FILE: &str = "settings.json";
pub const LAYOUT_FILE: &str = "layout.json";

/// 一次读取的结果。`Recovered` 表示原文件损坏或版本太新，已备份并恢复默认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome<T> {
    /// 正常读取；文件不存在时得到的是默认值
    Loaded(T),
    /// 原文件无法使用，已改名备份到 `backup`，`value` 是默认值
    Recovered { value: T, backup: PathBuf },
}

impl<T> LoadOutcome<T> {
    /// 取里面的数据。不关心是否经历过恢复时用它。
    pub fn into_value(self) -> T {
        match self {
            LoadOutcome::Loaded(value) => value,
            LoadOutcome::Recovered { value, .. } => value,
        }
    }

    /// 数据加上"是否从损坏恢复"的标志。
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

/// 存储层的错误。说明文字可以直接给用户看。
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

/// 读取设置。见模块文档的读取规则。
pub fn load_settings(dir: &Path) -> Result<LoadOutcome<Settings>, StorageError> {
    load_typed(&dir.join(SETTINGS_FILE))
}

/// 保存设置（原子写）。
pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), StorageError> {
    write_json(&dir.join(SETTINGS_FILE), settings)
}

/// 读取布局。见模块文档的读取规则。
pub fn load_layout(dir: &Path) -> Result<LoadOutcome<Layout>, StorageError> {
    load_typed(&dir.join(LAYOUT_FILE))
}

/// 保存布局（原子写）。
pub fn save_layout(dir: &Path, layout: &Layout) -> Result<(), StorageError> {
    write_json(&dir.join(LAYOUT_FILE), layout)
}

/// 原子写一个 JSON 文件：先写同目录临时文件，再改名覆盖。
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
            // 首次使用：文件还没有，直接给默认值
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
            // 损坏或版本无法处理：改名备份后恢复默认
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

/// 损坏文件的备份路径：首选原名加 `.bak`，例如 `layout.json.bak`。
/// 第一代备份已存在时退到 `.bak2`（旧 `.bak2` 被覆盖），保住第一代不被冲掉。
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

/// 解析并迁移到最新版本。`Err(())` 表示内容无法使用，调用方走恢复流程。
fn parse_and_migrate<T: DeserializeOwned>(text: &str) -> Result<T, ()> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| ())?;
    let migrated = migrate_value(value)?;
    serde_json::from_value(migrated).map_err(|_| ())
}

/// 每一步迁移：输入某个版本的 `Value`，输出版本加一的 `Value`。必须是纯函数。
type MigrationStep = fn(serde_json::Value) -> Result<serde_json::Value, ()>;

/// 迁移步骤表。第 0 项把版本 1 迁移到 2，第 n 项把版本 n+1 迁移到 n+2；表的长度
/// 必须等于 [`LATEST_SCHEMA_VERSION`] - 1（最低发布版本是 1，版本 0 从未发布）。
/// 当前最新版本是 1，还没有任何迁移步骤；引入版本 2 时在这里加一个
/// `migrate_1_to_2` 纯函数（表长变 1），并为它写单元测试。
static MIGRATIONS: &[MigrationStep] = &[];

/// 把一个 `Value` 迁移到最新版本。
///
/// - 版本号缺失、不是数字或超出范围：无法处理。
/// - 版本小于最新：按 `MIGRATIONS` 逐级迁移。
/// - 版本等于最新：原样通过。
fn migrate_value(value: serde_json::Value) -> Result<serde_json::Value, ()> {
    migrate_with(value, MIGRATIONS, LATEST_SCHEMA_VERSION)
}

/// 按给定迁移表把一个 `Value` 迁到 `latest` 版本。表的第 n 项（从 0 数）
/// 把版本 n+1 迁到 n+2，所以当前版本为 v 时取下标 v-1。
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
        // 当前版本 v 取下标 v-1（第 0 项迁 1 到 2）；版本 0 从未发布，下溢即无法处理
        let index = usize::try_from(current.checked_sub(1).ok_or(())?).map_err(|_| ())?;
        let step = table.get(index).ok_or(())?;
        value = step(value)?;
        current += 1;
    }
    if current == latest {
        Ok(value)
    } else {
        // 版本比最新还新：老程序不认识，无法处理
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
        // 原文件已被改名，再次读取相当于首次使用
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
        // 版本 0 从未发布过，迁移表里没有这一步
        std::fs::write(dir.join(LAYOUT_FILE), r#"{ "schema_version": 0 }"#).expect("写入不应失败");
        let outcome = load_layout(&dir).expect("读取不应失败");
        assert!(matches!(outcome, LoadOutcome::Recovered { .. }));

        // 版本号缺失或不是数字同样无法处理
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
        // 第一代备份原样保留，这次的坏文件进了第二代
        let first = std::fs::read_to_string(&bak).expect("读取备份不应失败");
        assert_eq!(first, "旧备份", "已存在的第一代备份不应被覆盖");
        let second = std::fs::read_to_string(dir.join("layout.json.bak2")).expect("读取不应失败");
        assert_eq!(second, broken, "坏文件应进 .bak2");
    }

    #[test]
    fn backup_failure_is_reported() {
        let (_guard, dir) = tmp_dir();
        // 两级备份路径都被目录占着，改名必然失败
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
        // 临时文件的位置被一个目录占着，写入会失败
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

        // 版本比最新还新：无法处理
        assert!(
            migrate_value(serde_json::json!({ "schema_version": LATEST_SCHEMA_VERSION + 1 }))
                .is_err()
        );
        // 负数与超大数同样无法处理
        assert!(migrate_value(serde_json::json!({ "schema_version": -1 })).is_err());
        assert!(migrate_value(serde_json::json!({ "schema_version": u64::MAX })).is_err());
        // 缺版本、非数字版本
        assert!(migrate_value(serde_json::json!({})).is_err());
        assert!(migrate_value(serde_json::json!({ "schema_version": null })).is_err());
    }

    // ---- migrate_with 的假表测试：每个步骤往 "marks" 数组追加一个标记， ----
    // ---- 结果数组的内容与顺序证明哪些步骤按什么顺序执行过。 ----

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

    /// 假迁移步骤：版本 1 到 2。
    fn fake_1_to_2(value: serde_json::Value) -> Result<serde_json::Value, ()> {
        push_mark(value, "1->2")
    }

    /// 假迁移步骤：版本 2 到 3。
    fn fake_2_to_3(value: serde_json::Value) -> Result<serde_json::Value, ()> {
        push_mark(value, "2->3")
    }

    #[test]
    fn migrate_with_runs_the_step_for_a_version_one_file() {
        // 版本 1 的文件、表 [1→2]、最新版本 2：第 0 项应被取到并执行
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
        // 版本 0 从未发布：没有迁移起点，必须判无法处理（不能下溢取到表末尾之外）
        let value = serde_json::json!({ "schema_version": 0 });
        assert!(migrate_with(value, &[fake_1_to_2], 2).is_err());
    }

    #[test]
    fn migrate_with_runs_the_steps_in_order() {
        // 版本 1 的文件、表 [1→2, 2→3]、最新版本 3：两个步骤按先后顺序都执行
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
        // 历史 0372697：第 n 步须取 table[n]（v 迁 v+1 用下标 v-1）；生产表为空时普通测试踩不到循环。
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
        // 护栏：缺字段、非整数、负数、超 u32 一律 Err 且不 panic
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
        // 表缺后一步（只有 1→2 但最新版本是 3）：迁到一半取不到步骤，判无法处理
        let value = serde_json::json!({ "schema_version": 1 });
        assert!(migrate_with(value, &[fake_1_to_2], 3).is_err());
    }

    /// 前面几条用的是假表。这两条盯着真实的表与真实的版本号：版本号往前走而忘了写
    /// 迁移步骤时，红的要是测试，不是用户的旧文件被判成损坏。

    #[test]
    fn migration_table_length_matches_the_latest_version() {
        // 第 n 项把版本 n+1 迁到 n+2，所以表长必须等于最新版本减一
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
