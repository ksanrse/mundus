use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use image::{ImageFormat, Rgba, RgbaImage};
use kernel::content_files::ContentFiles;
use serde_json::json;

use crate::mundus_core_host::MundusCoreHost;

use super::dates::{is_known_journal_folder_name, parse_date_from_stem};
use super::frontmatter::split_frontmatter;
use super::images::prepare_image_for_import;
use super::markdown::convert_markdown;
use super::runner::run_import;
use super::scanner::scan_vault;
use super::types::{PeriodKind, PeriodPlacement, PeriodicRule, PeriodicSelection, RunRequest};
use super::walk::walk_vault;
use super::wikilinks::VaultLookup;

#[test]
fn parses_daily_and_periodic_dates_multilingual() {
    assert!(is_known_journal_folder_name("Дневник"));
    assert!(is_known_journal_folder_name("Journal"));
    assert!(is_known_journal_folder_name("Tagebuch"));
    assert!(is_known_journal_folder_name("日記"));
    assert!(!is_known_journal_folder_name("Projects"));

    let d1 = parse_date_from_stem("2024-02-17", None).unwrap();
    assert_eq!(d1.period, PeriodKind::Daily);
    assert_eq!(d1.start_date.to_string(), "2024-02-17");

    let d2 = parse_date_from_stem("17.02.2024 Утро", None).unwrap();
    assert_eq!(d2.period, PeriodKind::Daily);
    assert_eq!(d2.start_date.to_string(), "2024-02-17");

    let w = parse_date_from_stem("2024-W07", None).unwrap();
    assert_eq!(w.period, PeriodKind::Weekly);
    assert_eq!(w.start_date.to_string(), "2024-02-12");
    assert_eq!(w.end_date.to_string(), "2024-02-18");

    let m_en = parse_date_from_stem("February, 2024", None).unwrap();
    assert_eq!(m_en.period, PeriodKind::Monthly);
    assert_eq!(m_en.start_date.to_string(), "2024-02-01");
    assert_eq!(m_en.end_date.to_string(), "2024-02-29");

    let m_ru = parse_date_from_stem("Февраль 2024", None).unwrap();
    assert_eq!(m_ru.period, PeriodKind::Monthly);
    assert_eq!(m_ru.end_date.to_string(), "2024-02-29");

    let q = parse_date_from_stem("2024-Q1", None).unwrap();
    assert_eq!(q.period, PeriodKind::Quarterly);
    assert_eq!(q.start_date.to_string(), "2024-01-01");
    assert_eq!(q.end_date.to_string(), "2024-03-31");

    let y = parse_date_from_stem("2024", None).unwrap();
    assert_eq!(y.period, PeriodKind::Yearly);
    assert_eq!(y.start_date.to_string(), "2024-01-01");
    assert_eq!(y.end_date.to_string(), "2024-12-31");
}

#[test]
fn markdown_converts_wikilinks_embeds_callouts_and_extra_frontmatter() {
    let raw = concat!(
        "---\n",
        "title: Итоги дня\n",
        "tags: [дневник, работа]\n",
        "mood: спокойно\n",
        "rating: 9\n",
        "---\n",
        "# План\n\n",
        "Связь с [[Проект Альфа|Альфа]] и пропавшая [[Нет Такого|Без скобок]].\n\n",
        "![[photo.png#invert_B|300]]\n\n",
        "> [!info]+ Заметка\n",
        "> Проверка callout и #инлайн-тег.\n\n",
        "- [x] Сделано\n",
        "- [ ] Осталось\n",
    );
    let (fm, body) = split_frontmatter(raw);
    assert_eq!(fm.title.as_deref(), Some("Итоги дня"));
    assert_eq!(fm.extra_props.len(), 2);

    let mut lookup = VaultLookup::default();
    lookup.register_note(
        "Projects/Проект Альфа.md",
        "Проект Альфа",
        &[],
        "note-alpha",
    );
    lookup.register_image(
        "Assets/photo.png",
        "photo.png",
        "mundus://image/deadbeef0000",
    );

    let converted = convert_markdown(body, &fm, &lookup);
    assert_eq!(converted.related_note_ids, vec!["note-alpha"]);
    assert_eq!(converted.unresolved_links, vec!["Нет Такого"]);
    assert!(converted.plain_text.contains("Без скобок"));
    assert!(!converted.plain_text.contains("[["));
    assert!(converted.tags.iter().any(|t| t == "инлайн-тег"));
    assert!(converted.plain_text.contains("Свойства"));
    assert!(converted.plain_text.contains("спокойно"));

    let json_str = serde_json::to_string(&converted.doc).unwrap();
    assert!(json_str.contains("mundus://image/deadbeef0000"));
    assert!(json_str.contains("mundus://note/note-alpha"));
    assert!(json_str.contains("\"type\":\"taskList\""));
}

#[test]
fn prepare_image_preserves_original_bytes_and_reads_dimensions() {
    let tmp = tempfile::tempdir().unwrap();
    let img_path = tmp.path().join("photo.png");
    write_textured_png(&img_path, 320, 240);
    let orig_size = std::fs::metadata(&img_path).unwrap().len();

    let walk = walk_vault(tmp.path()).unwrap();
    let prepared = prepare_image_for_import(&walk.images[0]).unwrap();
    assert_eq!(prepared.mime_type, "image/png");
    assert_eq!(prepared.bytes.len() as u64, orig_size);
    assert_eq!(prepared.width, Some(320));
    assert_eq!(prepared.height, Some(240));
}

#[tokio::test]
async fn end_to_end_import_and_idempotency_with_core_and_content_files() {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();

    // Build multilingual vault with daily journal, periodic monthly note, regular note,
    // maybe-journal date folder, template (must be skipped), and textured photo.
    std::fs::create_dir_all(vault.path().join("Дневник")).unwrap();
    std::fs::create_dir_all(vault.path().join("Заметки")).unwrap();
    std::fs::create_dir_all(vault.path().join("Логи")).unwrap();
    std::fs::create_dir_all(vault.path().join("Templates")).unwrap();
    std::fs::create_dir_all(vault.path().join("Assets")).unwrap();

    write_textured_png(&vault.path().join("Assets/sunset.png"), 256, 192);

    std::fs::write(
        vault.path().join("Дневник/17.02.2024.md"),
        concat!(
            "---\nmood: отлично\n---\n",
            "Сегодня работал над [[Идея]] и видел ![[sunset.png]].\n",
            "Ссылка в никуда: [[Несуществующая|Пусто]]. #жизнь\n",
        ),
    )
    .unwrap();
    std::fs::write(
        vault.path().join("Дневник/Февраль 2024.md"),
        "# Итоги февраля\nХороший месяц с [[17.02.2024]].\n",
    )
    .unwrap();
    std::fs::write(
        vault.path().join("Заметки/Идея.md"),
        "---\ntags: [проект]\n---\nГлавная заметка о продукте.\n",
    )
    .unwrap();
    for day in ["2024-03-01", "2024-03-02", "2024-03-03"] {
        std::fs::write(
            vault.path().join(format!("Логи/{day}.md")),
            "Краткий лог.\n",
        )
        .unwrap();
    }
    std::fs::write(
        vault.path().join("Templates/daily.md"),
        "Шаблон не должен импортироваться.\n",
    )
    .unwrap();

    // Step 1: Scan
    let plan = scan_vault(vault.path()).unwrap();
    assert_eq!(plan.stats.total_markdown, 6);
    assert_eq!(plan.stats.suggested_journal_count, 1);
    assert_eq!(plan.stats.maybe_journal_count, 3);
    assert_eq!(plan.skipped.templates, 1);
    assert_eq!(plan.periodic_summary.len(), 1);
    assert_eq!(plan.periodic_summary[0].kind, PeriodKind::Monthly);

    // Step 2: Run import with monthly notes placed at month end.
    let db_path = data.path().join("ark.db");
    let host = Arc::new(
        MundusCoreHost::open(db_path.to_str().unwrap())
            .await
            .unwrap(),
    );
    let content_files = ContentFiles::beside_database(&db_path).unwrap();
    let orig_img_size = std::fs::metadata(vault.path().join("Assets/sunset.png"))
        .unwrap()
        .len();

    let request = RunRequest {
        vault_path: vault.path().to_string_lossy().into_owned(),
        journal_paths: vec!["Дневник/17.02.2024.md".to_owned()],
        periodic: PeriodicSelection {
            monthly: PeriodicRule {
                as_journal: true,
                placement: PeriodPlacement::End,
            },
            ..PeriodicSelection::default()
        },
        sync_mode: true,
    };

    let report1 = run_import(
        request.clone(),
        host.clone(),
        content_files.clone(),
        Arc::new(Mutex::new(None)),
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap();

    assert_eq!(report1.created, 6);
    assert_eq!(report1.updated, 0);
    assert_eq!(report1.journal_imported, 2); // 17.02.2024 + Февраль 2024
    assert_eq!(report1.notes_imported, 4); // Идея + 3 Логи
    assert_eq!(report1.images_stored, 1);
    assert_eq!(report1.images_stored_bytes, orig_img_size);
    assert_eq!(report1.unresolved_links, vec!["Несуществующая"]);
    assert!(report1.tags_created >= 2);
    assert!(report1.links_created >= 4);

    // Verify objects exist in Mundus Core with expected `kind` and `createdAt`.
    let list_resp = host
        .request("objects.list", json!({ "typeId": "core.note" }))
        .await
        .unwrap();
    assert!(list_resp.ok);
    let items = list_resp.data.as_array().unwrap();
    assert_eq!(items.len(), 6);
    let feb_summary = items
        .iter()
        .find(|o| o["title"] == "Февраль 2024")
        .expect("monthly note imported");
    assert_eq!(feb_summary["propsJson"]["kind"], "journal");
    assert!(feb_summary["createdAt"]
        .as_str()
        .unwrap()
        .starts_with("2024-02-29"));

    // Step 3: Re-import must be 100% idempotent (0 created, 0 updated, 6 unchanged).
    let report2 = run_import(
        request,
        host.clone(),
        content_files,
        Arc::new(Mutex::new(None)),
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap();
    assert_eq!(report2.created, 0);
    assert_eq!(report2.updated, 0);
    assert_eq!(report2.unchanged, 6);

    if let Ok(owned) = Arc::try_unwrap(host) {
        owned
            .shutdown(std::time::Instant::now() + std::time::Duration::from_secs(5))
            .await
            .ok();
    }
}

fn write_textured_png(path: &Path, width: u32, height: u32) {
    let mut img = RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let r = ((x * 255 / width) as u8).wrapping_add(((x ^ y) & 31) as u8);
            let g = ((y * 255 / height) as u8).wrapping_add(((x.wrapping_mul(3) ^ y) & 31) as u8);
            let b = (((x + y) * 127 / (width + height)) as u8).wrapping_add((x & 15) as u8);
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    img.save_with_format(path, ImageFormat::Png).unwrap();
}
