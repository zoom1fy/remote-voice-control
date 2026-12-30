//! Обёртка над wavo: загрузка выбранной модели и распознавание сегмента.

use std::ops::ControlFlow;

/// Модель по умолчанию: GigaAM v4 (русский + английский, ~0.26 ГБ, есть hotwords).
pub const DEFAULT_MODEL: &str = "gigaam-v4";

pub struct Recognizer {
    model: wavo::Model,
    options: wavo::Options,
}

impl Recognizer {
    /// Загружает модель `name` из каталога wavo (короткое или полное имя: `gigaam-v4`,
    /// `gigaam-v3-ctc`, `parakeet-ultra`, …). Если модели нет в кэше — скачивает её
    /// в кэш Hugging Face. Hotwords включаются, только если модель их поддерживает.
    pub fn load(name: &str) -> anyhow::Result<Self> {
        let info = wavo::hub::lookup(name).map_err(|e| anyhow::anyhow!("модель «{name}»: {e}"))?;
        let name = info.name;
        let hub = wavo::hub::Hub::new();

        // Берём модель из кэша, а если её там нет — качаем (pull блокирующий, один раз при старте).
        let path = match hub.find(name) {
            Some(path) => path,
            None => {
                eprintln!("[model] {name} не найден, скачиваю…");
                // Сколько МиБ уже показано: перерисовываем строку только при заметном прогрессе.
                let mut shown_mb = u64::MAX;
                let pulled = hub.pull(name, |p| {
                    // p.done / p.total — байты; p.retrying / p.waiting — повторные попытки wavo.
                    let mb = p.done / (1024 * 1024);
                    let finished = p.total > 0 && p.done >= p.total;
                    if mb != shown_mb || finished {
                        let pct = (p.done.min(p.total) * 100)
                            .checked_div(p.total)
                            .unwrap_or(0);
                        // Поля фиксированной ширины, чтобы \r затирал предыдущую строку целиком.
                        eprint!(
                            "\r  {:>6.1} / {:.1} МБ ({pct:>3}%)",
                            p.done as f64 / 1_048_576.0,
                            p.total as f64 / 1_048_576.0,
                        );
                        shown_mb = mb;
                    }
                    ControlFlow::Continue(())
                });
                eprintln!(); // перевести строку после прогресса
                pulled?
            }
        };

        let model = wavo::Model::load(&path)
            .map_err(|e| anyhow::anyhow!("загрузка модели {name}: {e}"))?;
        eprintln!("[model] {name} на {}", model.device());

        // Hotwords есть не у всех моделей (у gigaam-v3-ctc, whisper и т.п. их нет).
        let mut options = wavo::Options::default();
        if info.hotwords() {
            options.hotwords = crate::commands::HOTWORDS
                .iter()
                .map(|s| s.to_string())
                .collect();
        }

        Ok(Self { model, options })
    }

    /// Распознаёт сегмент (16 кГц, моно, f32 в [-1, 1]) и возвращает текст.
    pub fn transcribe(&self, pcm: &[f32]) -> anyhow::Result<String> {
        if pcm.is_empty() {
            return Ok(String::new());
        }

        // Короткие сегменты (до 8 с) укладываются в одно окно модели — transcribe_long не нужен.
        let transcript = self
            .model
            .transcribe_with(pcm, &self.options)
            .map_err(|e| anyhow::anyhow!("распознавание: {e}"))?;
        Ok(transcript.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_are_known() {
        // Модель по умолчанию и запасные варианты есть в каталоге wavo (без сети).
        let default = wavo::hub::lookup(DEFAULT_MODEL).unwrap();
        assert_eq!(default.name, "gigaam-v4");
        assert!(default.hotwords());

        // CTC-вариант для слабых ПК: есть, но hotwords не поддерживает.
        let ctc = wavo::hub::lookup("gigaam-v3-ctc").unwrap();
        assert_eq!(ctc.name, "gigaam-v3-ctc");
        assert!(!ctc.hotwords());

        assert!(wavo::hub::lookup("parakeet-ultra").is_ok());
        assert!(wavo::hub::lookup("gigaam-v4-e2e-rnnt").is_ok()); // полное имя тоже принимается
        assert!(wavo::hub::lookup("no-such-model").is_err());
    }
}
