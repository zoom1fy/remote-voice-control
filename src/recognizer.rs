//! Обёртка над wavo: загрузка модели gigaam-v4 и распознавание сегмента.

use std::ops::ControlFlow;

/// Короткое имя модели в `wavo::hub`: GigaAM v4 (русский + английский, ~0.26 ГБ, есть hotwords).
const MODEL: &str = "gigaam-v4";

pub struct Recognizer {
    model: wavo::Model,
    options: wavo::Options,
}

impl Recognizer {
    /// Загружает модель (при отсутствии — скачивает в кэш Hugging Face) и включает hotwords.
    pub fn load() -> anyhow::Result<Self> {
        let hub = wavo::hub::Hub::new();

        // Берём модель из кэша, а если её там нет — качаем (pull блокирующий, один раз при старте).
        let path = match hub.find(MODEL) {
            Some(path) => path,
            None => {
                eprintln!("[model] {MODEL} не найден, скачиваю…");
                // Сколько МиБ уже показано: перерисовываем строку только при заметном прогрессе.
                let mut shown_mb = u64::MAX;
                let pulled = hub.pull(MODEL, |p| {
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
            .map_err(|e| anyhow::anyhow!("загрузка модели {MODEL}: {e}"))?;
        eprintln!("[model] {MODEL} на {}", model.device());

        // Язык не задаём: gigaam-v4 сам разбирается с русским и английским.
        let mut options = wavo::Options::default();
        options.hotwords = crate::commands::HOTWORDS
            .iter()
            .map(|s| s.to_string())
            .collect();

        Ok(Self { model, options })
    }

    /// Греет GPU, пока человек говорит. После простоя видеокарта в энергосбережении
    /// (на RTX 3070 — P8, 210 МГц), и короткий вызов её не будит: держим GPU занятой
    /// ~0.4 с подряд тишиной, тогда она выходит в рабочий режим (P0, 1755 МГц) и само
    /// распознавание идёт ~20–50 мс вместо ~170 мс. Результаты не нужны.
    pub fn warm_up(&self) {
        let silence = [0.0f32; 16_000]; // 1 с
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(400) {
            let _ = self.model.transcribe_with(&silence, &self.options);
        }
    }

    /// Распознаёт сегмент (16 кГц, моно, f32 в [-1, 1]) и возвращает текст.
    pub fn transcribe(&self, pcm: &[f32]) -> anyhow::Result<String> {
        if pcm.is_empty() {
            return Ok(String::new());
        }

        // Короткие сегменты (до 8 с) укладываются в одно окно gigaam (25 с) — transcribe_long не нужен.
        let transcript = self
            .model
            .transcribe_with(pcm, &self.options)
            .map_err(|e| anyhow::anyhow!("распознавание: {e}"))?;
        Ok(transcript.text)
    }
}
