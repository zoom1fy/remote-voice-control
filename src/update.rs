//! Автообновление: проверка последнего релиза на GitHub, скачивание нового exe
//! и подмена файла на месте (портативная версия — один exe, без установщика).
//!
//! Обновление проверяется в фоне при старте (`spawn_background_check`) или вручную:
//! `voice-cmd update [--force]`. Новый exe скачивается рядом со старым
//! (`voice-cmd.exe.new`), затем рабочий exe переименовывается в `voice-cmd.exe.old`
//! (на Windows запущенный exe переименовать можно), а новый встаёт на его место и
//! заработает при следующем запуске. `voice-cmd.exe.old` удаляется при старте.

use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, bail};

/// Последний релиз репозитория zoom1fy/remote-voice-control по API GitHub.
const LATEST_URL: &str = "https://api.github.com/repos/zoom1fy/remote-voice-control/releases/latest";
/// Имя файла-ассета с готовым exe (его прикладывает release-воркфлоу).
const ASSET_NAME: &str = "voice-cmd.exe";
/// Временный файл рядом с exe, куда качается обновление.
const NEW_NAME: &str = "voice-cmd.exe.new";
/// Старый exe после подмены (удаляется при следующем запуске).
const OLD_NAME: &str = "voice-cmd.exe.old";
/// Переменная окружения, отключающая фоновую проверку обновлений.
const DISABLE_ENV: &str = "VOICE_CMD_NO_UPDATE";

/// Текущая версия программы (из Cargo.toml).
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Запускает фоновую проверку обновлений: не блокирует старт и не шумит при
/// недоступной сети. Если вышла новая версия — скачает и подменит exe.
pub fn spawn_background_check() {
    if std::env::var_os(DISABLE_ENV).is_some() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("voice-cmd-update".into())
        .spawn(|| match check_and_install(current_version(), false) {
            Ok(Some(tag)) => eprintln!(
                "[update] обновление {tag} установлено — вступит в силу при следующем запуске"
            ),
            Ok(None) => {}
            // Фоновая проверка не должна мешать работе: сеть/API недоступны — молчим.
            Err(_) => {}
        });
}

/// Удаляет оставшиеся от прошлого обновления файлы (`voice-cmd.exe.old` / `.new`).
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        cleanup_in(dir);
    }
}

fn cleanup_in(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(OLD_NAME));
    let _ = std::fs::remove_file(dir.join(NEW_NAME));
}

/// Проверяет последний релиз на GitHub. Если он новее `current` (или `force`) —
/// скачивает `voice-cmd.exe` и подменяет им текущий exe. Возвращает тег релиза,
/// если обновление установлено.
pub fn check_and_install(current: &str, force: bool) -> anyhow::Result<Option<String>> {
    let agent = agent();
    let (tag, url) = latest_release(&agent)?;
    if !force && !is_newer(&tag, current) {
        return Ok(None);
    }

    let exe = std::env::current_exe().context("не удалось определить путь к exe")?;
    let dir = exe.parent().context("у exe нет папки")?;
    let new_path = dir.join(NEW_NAME);

    eprintln!("[update] скачиваю {tag}…");
    download(&agent, &url, &new_path)?;
    install(&exe, &new_path)?;
    Ok(Some(tag))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .build()
        .into()
}

/// Последний релиз: тег и ссылка на ассет `voice-cmd.exe`.
fn latest_release(agent: &ureq::Agent) -> anyhow::Result<(String, String)> {
    let mut resp = agent
        .get(LATEST_URL)
        .header("User-Agent", format!("voice-cmd/{}", current_version()))
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("запрос к GitHub API")?;
    let body = resp
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .context("чтение ответа GitHub API")?;
    let json: serde_json::Value = serde_json::from_str(&body).context("разбор ответа GitHub API")?;

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .context("в ответе GitHub нет tag_name")?
        .to_string();
    let url = json
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|assets| {
            assets
                .iter()
                .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(ASSET_NAME))
        })
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|u| u.as_str())
        .with_context(|| format!("в релизе {tag} нет файла {ASSET_NAME}"))?
        .to_string();
    Ok((tag, url))
}

/// Скачивает файл по ссылке во временный путь и проверяет, что это похоже на exe.
fn download(agent: &ureq::Agent, url: &str, path: &Path) -> anyhow::Result<()> {
    let resp = agent
        .get(url)
        .header("User-Agent", format!("voice-cmd/{}", current_version()))
        .call()
        .context("скачивание обновления")?;
    let mut file = std::fs::File::create(path)
        .with_context(|| format!("создаю {}", path.display()))?;
    let mut reader = resp.into_body().into_reader();
    let size = io::copy(&mut reader, &mut file).context("запись обновления")?;
    drop(file);

    // Простая проверка, что скачался именно exe (а не страница ошибки): сигнатура MZ и размер.
    let mut head = [0u8; 2];
    let mut f = std::fs::File::open(path)?;
    f.read_exact(&mut head)?;
    drop(f);
    if size <= 1_000_000 || &head != b"MZ" {
        let _ = std::fs::remove_file(path);
        bail!("скачанный файл не похож на voice-cmd.exe ({size} байт)");
    }
    Ok(())
}

/// Подменяет работающий exe новым: старый → `.old`, новый → на место старого.
/// На Windows запущенный exe можно переименовать; текущий процесс продолжает
/// работать из `.old`, а новый файл заработает при следующем запуске.
fn install(exe: &Path, new_path: &Path) -> anyhow::Result<()> {
    let dir = exe.parent().context("у exe нет папки")?;
    let old_path = dir.join(OLD_NAME);
    let _ = std::fs::remove_file(&old_path);
    std::fs::rename(exe, &old_path)
        .with_context(|| format!("переименовываю {} в {}", exe.display(), old_path.display()))?;
    if let Err(e) = std::fs::rename(new_path, exe) {
        // Откат: возвращаем старый exe на место.
        let _ = std::fs::rename(&old_path, exe);
        let _ = std::fs::remove_file(new_path);
        return Err(e).with_context(|| format!("заменяю {} новой версией", exe.display()));
    }
    // Обычно .old ещё занят текущим процессом — тогда его удалит cleanup_old() при старте.
    let _ = std::fs::remove_file(&old_path);
    Ok(())
}

/// Сравнивает версии вида `1.2.3` / `v1.2.3`: `latest` новее `current`?
/// Нечисловые хвосты (`-beta`) отбрасываются; нераспознанная версия — не новее.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(new), Some(cur)) = (parse_version(latest), parse_version(current)) else {
        return false;
    };
    let len = new.len().max(cur.len());
    for i in 0..len {
        let a = new.get(i).copied().unwrap_or(0);
        let b = cur.get(i).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

fn parse_version(s: &str) -> Option<Vec<u64>> {
    let s = s.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    // Отбрасываем предрилизный хвост: 1.2.3-beta → 1.2.3.
    let s = s.split(['-', '+']).next()?;
    let parts: Vec<u64> = s.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.1.0", "1.0.9"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(is_newer("1.0.1", "v1.0.0")); // с «v» и без
        assert!(is_newer("v1.0.0.1", "1.0.0"));
        assert!(is_newer("v1.0.0-beta", "0.9.0"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.9", "1.0.0"));
        assert!(!is_newer("v1.0", "1.0.0"));
        assert!(!is_newer("latest", "1.0.0"));
        assert!(!is_newer("v1.x.0", "1.0.0"));
        assert!(!is_newer("", "1.0.0"));
    }

    #[test]
    fn install_replaces_exe() {
        let dir = std::env::temp_dir().join(format!("voice-cmd-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("voice-cmd.exe");
        let new = dir.join(NEW_NAME);
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(&new, b"new").unwrap();

        install(&exe, &new).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!new.exists());
        // В тесте .old никем не занят и уже удалён — тоже допустимо.
        assert!(!dir.join(OLD_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_removes_leftovers() {
        let dir = std::env::temp_dir().join(format!("voice-cmd-clean-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(OLD_NAME), b"old").unwrap();
        std::fs::write(dir.join(NEW_NAME), b"new").unwrap();
        std::fs::write(dir.join("voice-cmd.exe"), b"exe").unwrap();

        cleanup_in(&dir);
        assert!(!dir.join(OLD_NAME).exists());
        assert!(!dir.join(NEW_NAME).exists());
        assert!(dir.join("voice-cmd.exe").exists(), "сам exe не трогаем");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_urls_are_consistent() {
        assert!(LATEST_URL.contains("zoom1fy/remote-voice-control"));
        assert!(LATEST_URL.starts_with("https://api.github.com/"));
        assert_eq!(ASSET_NAME, "voice-cmd.exe");
    }
}
