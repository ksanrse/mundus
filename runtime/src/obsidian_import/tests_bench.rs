use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use image::{ImageFormat, Rgb, RgbImage};
use kernel::content_files::ContentFiles;
use tempfile::TempDir;

use super::runner::run_import;
use super::scanner::scan_vault;
use super::types::{PeriodPlacement, PeriodicRule, PeriodicSelection, RunRequest};
use crate::mundus_core_host::MundusCoreHost;

fn make_photo(path: &Path, width: u32, height: u32, fmt: ImageFormat, seed: u32) {
    let mut img = RgbImage::new(width, height);
    let mut rng = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    for y in 0..height {
        let fy = y as f32 / height as f32;
        for x in 0..width {
            let fx = x as f32 / width as f32;
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((rng >> 24) as i32 % 9) - 4;
            let wave = ((fx * 7.0 + fy * 4.0 + seed as f32).sin() * 24.0) as i32;
            let r = (35.0 + fx * 175.0 + (1.0 - fy) * 35.0) as i32 + wave + grain;
            let g = (45.0 + fy * 165.0 + fx * 30.0) as i32 - wave / 2 + grain;
            let b = (90.0 + (1.0 - fx) * 140.0 + fy * 20.0) as i32 + grain;
            img.put_pixel(
                x,
                y,
                Rgb([
                    r.clamp(0, 255) as u8,
                    g.clamp(0, 255) as u8,
                    b.clamp(0, 255) as u8,
                ]),
            );
        }
    }
    img.save_with_format(path, fmt).unwrap();
}

async fn run_vault_measurement(label: &str, vault_path: &Path) {
    let plan = scan_vault(vault_path).unwrap();

    println!("=== BENCH [{label}] ===");
    println!(
        concat!(
            "SCAN: markdown={} suggested_journal={} maybe_journal={} regular={} ",
            "tags={} links={} unresolved={} skipped_templates={} skipped_scripts={} ",
            "images={} total_bytes={} scan_ms={}"
        ),
        plan.stats.total_markdown,
        plan.stats.suggested_journal_count,
        plan.stats.maybe_journal_count,
        plan.stats.regular_notes_count,
        plan.stats.total_tags,
        plan.stats.total_links,
        plan.stats.unresolved_links,
        plan.skipped.templates,
        plan.skipped.scripts,
        plan.images.total_count,
        plan.images.total_bytes,
        plan.stats.scan_duration_ms
    );
    println!(
        "PERIODIC: {:?}",
        plan.periodic_summary
            .iter()
            .map(|p| format!("{:?}={} ({})", p.kind, p.count, p.sample_title))
            .collect::<Vec<_>>()
    );

    let db_dir = TempDir::new().unwrap();
    let db_path = db_dir.path().join("ark.db");
    let host = Arc::new(
        MundusCoreHost::open(db_path.to_str().unwrap())
            .await
            .unwrap(),
    );
    let content_files = ContentFiles::beside_database(&db_path).unwrap();

    let journal_paths: Vec<String> = plan
        .files
        .iter()
        .filter(|f| f.suggested_journal)
        .map(|f| f.rel_path.clone())
        .collect();
    let req = RunRequest {
        vault_path: vault_path.to_string_lossy().to_string(),
        journal_paths,
        periodic: PeriodicSelection {
            weekly: PeriodicRule {
                as_journal: true,
                placement: PeriodPlacement::End,
            },
            monthly: PeriodicRule {
                as_journal: true,
                placement: PeriodPlacement::End,
            },
            quarterly: PeriodicRule {
                as_journal: false,
                placement: PeriodPlacement::End,
            },
            yearly: PeriodicRule {
                as_journal: true,
                placement: PeriodPlacement::Start,
            },
        },
        sync_mode: false,
    };

    let r1 = run_import(
        req.clone(),
        host.clone(),
        content_files.clone(),
        Arc::new(Mutex::new(None)),
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap();
    println!(
        concat!(
            "RUN1: created={} updated={} unchanged={} notes={} journal={} ",
            "tags={} links={} imgs={} stored={}B unresolved={} ms={}"
        ),
        r1.created,
        r1.updated,
        r1.unchanged,
        r1.notes_imported,
        r1.journal_imported,
        r1.tags_created,
        r1.links_created,
        r1.images_stored,
        r1.images_stored_bytes,
        r1.unresolved_links.len(),
        r1.duration_ms
    );

    let r2 = run_import(
        req,
        host.clone(),
        content_files,
        Arc::new(Mutex::new(None)),
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap();
    println!(
        "RUN2(idempotent): created={} updated={} unchanged={} ms={}",
        r2.created, r2.updated, r2.unchanged, r2.duration_ms
    );
    assert_eq!(r2.created, 0);
    assert_eq!(r2.updated, 0);
    assert_eq!(r2.unchanged, r1.created);

    if let Ok(owned) = Arc::try_unwrap(host) {
        owned
            .shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5))
            .await
            .ok();
    }
}

#[tokio::test]
async fn russian_photo_vault_and_optional_real_vault_benchmark() {
    let tmp = TempDir::new().unwrap();
    let v = tmp.path();
    std::fs::create_dir_all(v.join("Дневник")).unwrap();
    std::fs::create_dir_all(v.join("Заметки")).unwrap();
    std::fs::create_dir_all(v.join("Вложения")).unwrap();
    std::fs::create_dir_all(v.join("Шаблоны")).unwrap();

    make_photo(
        &v.join("Вложения/sunset.png"),
        256,
        192,
        ImageFormat::Png,
        1,
    );
    make_photo(&v.join("Вложения/walk.png"), 320, 240, ImageFormat::Png, 2);
    make_photo(&v.join("Вложения/desk.png"), 224, 168, ImageFormat::Png, 3);

    std::fs::write(
        v.join("Дневник/15.02.2025.md"),
        concat!(
            "---\nmood: 9\nweather: солнечно\n---\n# Прогулка\n\n",
            "Отличный день! См. [[Заметки/Книги]] #жизнь\n\n",
            "![[sunset.png]]\n![[walk.png]]\n",
        ),
    )
    .unwrap();
    std::fs::write(
        v.join("Дневник/2025-W07.md"),
        "# Неделя 7\n\nИтоги недели и ссылка на [[Дневник/15.02.2025]].\n",
    )
    .unwrap();
    std::fs::write(
        v.join("Дневник/2025-02.md"),
        "# Февраль 2025\n\nИтоги месяца.\n",
    )
    .unwrap();
    std::fs::write(
        v.join("Заметки/Книги.md"),
        "# Книги\n\nСписок книг и ![[desk.png]] + [[Несуществующая ссылка]] #чтение\n",
    )
    .unwrap();
    std::fs::write(v.join("Шаблоны/Ежедневная.md"), "# {{date}}\n").unwrap();

    run_vault_measurement("RussianPhotoVault", v).await;

    if let Ok(ext) = std::env::var("OBSIDIAN_REAL_VAULT") {
        let ext_path = Path::new(&ext);
        assert!(
            ext_path.exists(),
            "OBSIDIAN_REAL_VAULT path does not exist: {ext}"
        );
        run_vault_measurement("Personal-Wiki", ext_path).await;
    }
}
