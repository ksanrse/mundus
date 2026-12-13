//! Gzip для снимков базы: свежий бэкап сжимается в `<id>.gz` сразу после
//! публикации Core, а restore/validate прозрачно распаковывают его рядом
//! перед вызовом Core. Fail-open: ошибка сжатия оставляет plain-файл.

use std::path::{Path, PathBuf};

use super::validated_backups_dir;

/// Сжать свежий бэкап в `<dest>.gz` и удалить оригинал.
pub(super) async fn compress_backup_file(dest: &Path) -> Result<PathBuf, String> {
    let gz_path = PathBuf::from(format!("{}.gz", dest.display()));
    let src = dest.to_path_buf();
    let dst = gz_path.clone();
    let task = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let input = std::fs::File::open(&src).map_err(|e| format!("open {src:?}: {e}"))?;
        let output = std::fs::File::create(&dst).map_err(|e| format!("create {dst:?}: {e}"))?;
        let mut encoder = flate2::write::GzEncoder::new(output, flate2::Compression::new(6));
        let mut reader = std::io::BufReader::new(input);
        std::io::copy(&mut reader, &mut encoder).map_err(|e| format!("gzip copy: {e}"))?;
        encoder.finish().map_err(|e| format!("gzip finish: {e}"))?;
        Ok(())
    });
    task.await.map_err(|e| format!("gzip task: {e}"))??;
    std::fs::remove_file(dest).map_err(|e| format!("remove plain {dest:?}: {e}"))?;
    Ok(gz_path)
}

/// Сжать все существующие plain-бэкапы (без `.gz`-пары) — ретроактивно для
/// снимков, сделанных до появления сжатия. Вызывается один раз на старте.
pub(super) async fn compress_existing_backups(data_dir: &Path) -> usize {
    let dir = match super::validated_backups_dir(data_dir, false) {
        Ok(Some(dir)) => dir,
        _ => return 0,
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut done = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if !super::parse_backup_timestamp(&name).is_some() || name.ends_with(".gz") {
            continue;
        }
        if dir.join(format!("{name}.gz")).exists() {
            // Снимок уже сжат, plain — мусор после падения посреди сжатия.
            let _ = std::fs::remove_file(&path);
            continue;
        }
        match compress_backup_file(&path).await {
            Ok(_) => done += 1,
            Err(e) => eprintln!("[db-backup] compress existing {name} skipped: {e}"),
        }
    }
    done
}

/// Если запрошен `<id>.gz`, распаковать его в `<id>` рядом для Core.
/// Возвращает id для Core и путь временного plain-файла, если он был создан.
pub(super) async fn prepare_plain_for_core(
    data_dir: &Path,
    id: &str,
) -> Result<(String, Option<PathBuf>), String> {
    let Some(plain) = id.strip_suffix(".gz") else {
        return Ok((id.to_string(), None));
    };
    let Some(dir) = validated_backups_dir(data_dir, false)? else {
        return Ok((id.to_string(), None));
    };
    let gz = dir.join(id);
    if !gz.is_file() {
        return Ok((id.to_string(), None));
    }
    let out = dir.join(plain);
    if out.is_file() {
        return Ok((plain.to_string(), None));
    }
    let gz2 = gz.clone();
    let out2 = out.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let input = std::fs::File::open(&gz2).map_err(|e| format!("open {gz2:?}: {e}"))?;
        let mut decoder = flate2::read::GzDecoder::new(input);
        let mut output =
            std::fs::File::create(&out2).map_err(|e| format!("create {out2:?}: {e}"))?;
        std::io::copy(&mut decoder, &mut output).map_err(|e| format!("gunzip copy: {e}"))?;
        std::io::Write::flush(&mut output).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("gunzip task: {e}"))??;
    Ok((plain.to_string(), Some(out)))
}
