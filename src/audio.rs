//! Микрофон → 16 кГц моно → VAD (earshot) → готовые речевые сегменты.
//!
//! `start()` поднимает один фоновый поток: в нём открывается поток cpal (он живёт
//! на том же потоке, что и цикл обработки), ресемплинг в 16 кГц, VAD и сегментатор.
//! Аудио-колбэк cpal только конвертирует сэмплы в моно f32 и шлёт их в канал.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use earshot::Detector;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// Целевая частота сегментов, Гц.
const TARGET_RATE: u32 = 16_000;
/// Кадр VAD: 256 сэмплов = 16 мс при 16 кГц.
const FRAME: usize = 256;
// --- Автокалибровка VAD по шуму комнаты ----------------------------------------
// Earshot даёт score кадра 0..1; абсолютные пороги зависят от микрофона и шума в комнате.
// Поэтому пороги считаются от оценки фона: тихий микрофон → чувствительнее, шумный → строже.

/// Оценка фонового шума (средний score в тишине) в начале работы. При 0.30 пороги
/// совпадают с прежними фиксированными: старт 0.65, речь 0.50, тишина 0.40.
const NOISE_INIT: f32 = 0.30;
/// Автокалибровка: доля разницы, на которую оценка шума тянется к score тихого кадра.
/// Вверх — медленно (чтобы речь не задирала оценку), вниз — быстрее.
const NOISE_ALPHA_UP: f32 = 0.004;
const NOISE_ALPHA_DOWN: f32 = 0.02;
/// Пределы оценки шума.
const NOISE_MIN: f32 = 0.08;
const NOISE_MAX: f32 = 0.55;
/// Пороги как смещения от шума и их пределы. Шум 0.30 → 0.65 / 0.50 / 0.40.
/// Минимумы речи/тишины — не ниже 0.45/0.40: иначе на тихом микрофоне затухающий
/// после речи score earshot (0.3–0.5) считался бы речью/нейтралью и конец фразы
/// (запасной путь) заметно запаздывал бы.
const START_OFFSET: f32 = 0.35;
const START_MIN: f32 = 0.55;
const START_MAX: f32 = 0.85;
const SPEECH_OFFSET: f32 = 0.20;
const SPEECH_MIN: f32 = 0.45;
const SPEECH_MAX: f32 = 0.70;
const SILENCE_OFFSET: f32 = 0.10;
const SILENCE_MIN: f32 = 0.40;
const SILENCE_MAX: f32 = 0.60;
/// Пре-ролл: сколько держать кадров до начала речи, мс.
const PRE_ROLL_MS: usize = 256;
/// Столько тишины подряд завершает сегмент, мс. Основной путь команд — ранний
/// (Partial), это запасной срок для фраз, не сработавших по ходу речи.
const SILENCE_MS: usize = 300;
/// Как часто во время речи отдавать снимок сегмента для раннего распознавания, мс
/// (96 мс = 6 кадров: подтверждение из двух снимков приходит быстрее).
const PARTIAL_MS: usize = 96;
/// Максимальная длина сегмента, мс: дальше отрезаем и отправляем.
const MAX_SEGMENT_MS: usize = 8_000;
/// Минимум речи (кадров со score >= порога речи) в сегменте, мс.
const MIN_SPEECH_MS: usize = 150;
/// Сколько оставить после последнего громкого кадра при обрезке хвоста, мс.
const TAIL_MS: usize = 200;
/// Желаемый размер входного чанка FFT-ресемплера, сэмплов: 240 при 48 кГц — это 5 мс
/// буферизации (было 1024 = 21 мс); качество и тесты при этом сохраняются.
const RESAMPLE_CHUNK: usize = 240;
/// Частота среза ФВЧ, Гц (два звена, 4-й порядок): давит 50 Гц и нижние гармоники гула.
const HIGHPASS_HZ: f64 = 180.0;
/// Добротность режекторов на гармониках гула: при 250 Гц полоса ~17 Гц.
const NOTCH_Q: f64 = 15.0;
/// Как часто просыпаться, чтобы проверить, жив ли поток микрофона.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Сколько нет данных от микрофона, чтобы считать поток зависшим и переоткрыть его, мс.
const IDLE_REOPEN_MS: u32 = 3000;
/// Пауза перед повторной попыткой открыть микрофон.
const RECOVERY_DELAY: Duration = Duration::from_millis(500);

/// Кадров VAD в `ms` миллисекундах (с округлением вверх).
const fn frames(ms: usize) -> usize {
    (ms * TARGET_RATE as usize / 1000).div_ceil(FRAME)
}

const PRE_ROLL_FRAMES: usize = frames(PRE_ROLL_MS); // 16 кадров
const SILENCE_FRAMES: usize = frames(SILENCE_MS); // 19 кадров
const PARTIAL_FRAMES: usize = frames(PARTIAL_MS); // 6 кадров (96 мс)
const MAX_SEGMENT_FRAMES: usize = frames(MAX_SEGMENT_MS); // 500 кадров
const MIN_SPEECH_FRAMES: usize = frames(MIN_SPEECH_MS); // 10 кадров
const TAIL_FRAMES: usize = frames(TAIL_MS); // 13 кадров

/// События аудиопайплайна для главного потока.
#[derive(Debug)]
pub enum Event {
    /// Началась речь (сегмент ещё копится).
    SpeechStarted,
    /// Снимок ещё не законченного сегмента (каждые ~128 мс речи): главный поток
    /// распознаёт его, не дожидаясь тишины.
    Partial(Vec<f32>),
    /// Готовый сегмент речи: 16 кГц, моно, f32 в [-1, 1].
    Segment(Vec<f32>),
}

/// Запускает прослушивание микрофона в фоновом потоке.
/// Возвращает канал событий: начало речи и готовые сегменты.
pub fn start() -> Result<Receiver<Event>> {
    let (seg_tx, seg_rx) = channel::<Event>();
    // Через ready поток сообщает, удалось ли открыть микрофон: ошибка должна
    // вернуться из start(), а не потеряться в фоне.
    let (ready_tx, ready_rx) = channel::<Result<()>>();

    thread::Builder::new()
        .name("voice-cmd-audio".to_owned())
        .spawn(move || run(seg_tx, ready_tx))
        .context("не удалось создать аудиопоток")?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(seg_rx),
        Ok(Err(e)) => Err(e),
        Err(_) => bail!("аудиопоток завершился, не сообщив о готовности"),
    }
}

/// Всё в одном фоновом потоке: открытие микрофона, ресемплинг, VAD, сегментация.
/// Если поток микрофона оборвался (USB выдернули, драйвер сбоит) или данные перестали
/// идти — переоткрывает устройство и продолжает слушать.
fn run(seg_tx: Sender<Event>, ready_tx: Sender<Result<()>>) {
    let mut vad = Vad::new(seg_tx);
    let mut filter = PreFilter::new();
    // Результат самой первой попытки открыть микрофон уходит в `start()`.
    let mut announced = false;

    loop {
        // Сырые моно-сэмплы с частотой устройства: аудио-колбэк → этот поток.
        let (raw_tx, raw_rx) = channel::<Vec<f32>>();
        // Сигнал от колбэка ошибок cpal: поток сломался, пора переоткрывать.
        let (err_tx, err_rx) = channel::<()>();

        let opened = open_microphone(raw_tx, err_tx).and_then(|(stream, rate)| {
            let resampler = StreamResampler::new(rate)?;
            Ok((stream, resampler))
        });
        let (stream, mut resampler) = match opened {
            Ok(v) => v,
            Err(e) => {
                if announced {
                    eprintln!("[mic] не удалось открыть микрофон: {e}; пробую снова");
                } else {
                    let _ = ready_tx.send(Err(e));
                    announced = true;
                }
                thread::sleep(RECOVERY_DELAY);
                continue;
            }
        };
        if announced {
            eprintln!("[mic] захват восстановлен");
        } else {
            let _ = ready_tx.send(Ok(()));
            announced = true;
        }

        // Поток cpal живёт, пока крутится цикл; выходим на переоткрытие, когда колбэк
        // ошибок сообщил о сбое или данные не идут дольше IDLE_REOPEN_MS. Если закрыт
        // приёмник событий (программа выходит) — завершаем поток совсем.
        let mut pcm = Vec::new();
        let mut silent_ms = 0u32;
        loop {
            match raw_rx.recv_timeout(POLL_INTERVAL) {
                Ok(mono) => {
                    silent_ms = 0;
                    pcm.clear();
                    resampler.push(&mono, &mut pcm);
                    // Чистим звук до VAD: гул 50 Гц и его гармоники заставляли earshot
                    // видеть «речь» в тишине. Распознавателю тоже уходит очищенный звук.
                    filter.process(&mut pcm);
                    if !vad.push_16k(&pcm) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if err_rx.try_recv().is_ok() {
                        eprintln!("[mic] поток прервался — переоткрываю");
                        break;
                    }
                    silent_ms += POLL_INTERVAL.as_millis() as u32;
                    if silent_ms >= IDLE_REOPEN_MS {
                        eprintln!("[mic] нет данных {IDLE_REOPEN_MS} мс — переоткрываю");
                        break;
                    }
                }
                // Колбэк (и его отправитель) умер вместе с потоком.
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        drop(stream);
        thread::sleep(RECOVERY_DELAY);
    }
}

/// Чистка звука до VAD и распознавания: ФВЧ 180 Гц (два звена, 4-й порядок) и режекторы
/// на гармониках сетевого гула 50 Гц — 150, 250, 350, 450 Гц. Без неё гул с микрофона
/// поднимал score earshot до 0.6–0.8 в тишине: VAD резал «сегменты» из гула, а gigaam
/// галлюцинировал на них слова команд.
struct PreFilter {
    stages: [Biquad; 6],
}

impl PreFilter {
    fn new() -> Self {
        Self {
            stages: [
                Biquad::highpass(HIGHPASS_HZ),
                Biquad::highpass(HIGHPASS_HZ),
                Biquad::notch(150.0, NOTCH_Q),
                Biquad::notch(250.0, NOTCH_Q),
                Biquad::notch(350.0, NOTCH_Q),
                Biquad::notch(450.0, NOTCH_Q),
            ],
        }
    }

    /// Прогоняет сэмплы через все звенья на месте.
    fn process(&mut self, samples: &mut [f32]) {
        for stage in &mut self.stages {
            stage.process(samples);
        }
    }
}

/// Один biquad-фильтр (direct form II transposed).
struct Biquad {
    /// Нормированные коэффициенты (b0, b1, b2, a1, a2).
    coeffs: [f32; 5],
    /// Состояние фильтра.
    state: [f32; 2],
}

impl Biquad {
    /// ФВЧ Баттерворта (Q = 1/√2).
    fn highpass(hz: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * hz / TARGET_RATE as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self::new(
            (1.0 + cos) / 2.0 / a0,
            -(1.0 + cos) / a0,
            (1.0 + cos) / 2.0 / a0,
            -2.0 * cos / a0,
            (1.0 - alpha) / a0,
        )
    }

    /// Режектор (notch) на частоту `hz` с добротностью `q`.
    fn notch(hz: f64, q: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * hz / TARGET_RATE as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self::new(
            1.0 / a0,
            -2.0 * cos / a0,
            1.0 / a0,
            -2.0 * cos / a0,
            (1.0 - alpha) / a0,
        )
    }

    fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            coeffs: [b0 as f32, b1 as f32, b2 as f32, a1 as f32, a2 as f32],
            state: [0.0; 2],
        }
    }

    fn process(&mut self, samples: &mut [f32]) {
        let [b0, b1, b2, a1, a2] = self.coeffs;
        let [s1, s2] = &mut self.state;
        for s in samples.iter_mut() {
            let x = *s;
            let y = b0 * x + *s1;
            *s1 = b1 * x - a1 * y + *s2;
            *s2 = b2 * x - a2 * y;
            *s = y;
        }
    }
}

/// Открывает микрофон по умолчанию и запускает захват. Возвращает поток (его нужно
/// держать живым) и частоту устройства. Ошибки потока cpal шлёт в `err_tx`.
fn open_microphone(raw_tx: Sender<Vec<f32>>, err_tx: Sender<()>) -> Result<(cpal::Stream, u32)> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .context("микрофон не найден: в системе нет устройства ввода по умолчанию")?;
    let supported = device
        .default_input_config()
        .context("не удалось получить формат микрофона по умолчанию")?;

    let format = supported.sample_format();
    let config = supported.config();
    let rate = config.sample_rate;
    let channels = config.channels as usize;

    let name = device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "неизвестное устройство".to_owned());
    eprintln!("[mic] {name}: {rate} Гц, {channels} кан.");

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, channels, raw_tx, err_tx),
        SampleFormat::I16 => build::<i16>(&device, config, channels, raw_tx, err_tx),
        SampleFormat::U16 => build::<u16>(&device, config, channels, raw_tx, err_tx),
        other => bail!("формат сэмплов микрофона не поддержан: {other:?} (нужен F32, I16 или U16)"),
    }?;
    stream.play().context("не удалось запустить захват с микрофона")?;
    Ok((stream, rate))
}

/// Создаёт входной поток для формата сэмплов `T`.
/// Колбэк работает на аудио-потоке: конвертация в f32, сведение каналов в моно
/// (среднее) и отправка в канал; ошибка отправки (закрытый канал) игнорируется.
fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: usize,
    raw_tx: Sender<Vec<f32>>,
    err_tx: Sender<()>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let stream = device
        .build_input_stream(
            config,
            move |samples: &[T], _: &cpal::InputCallbackInfo| {
                let frames = samples.len() / channels;
                if frames == 0 {
                    return;
                }
                let mut mono = Vec::with_capacity(frames);
                for frame in samples.chunks_exact(channels) {
                    let sum: f32 = frame.iter().map(|s| s.to_sample::<f32>()).sum();
                    let avg = sum / channels as f32;
                    // NaN/∞ от сломанного драйвера превращаем в тишину.
                    mono.push(if avg.is_finite() { avg } else { 0.0 });
                }
                let _ = raw_tx.send(mono);
            },
            move |e: cpal::Error| {
                eprintln!("[mic] ошибка потока: {e} ({:?})", e.kind());
                let _ = err_tx.send(());
            },
            None,
        )
        .context("не удалось открыть входной поток микрофона")?;
    Ok(stream)
}

/// Потоковый ресемплер в 16 кГц (FFT, rubato). При 16 кГц на устройстве не создаётся.
struct StreamResampler {
    /// `None`, если частота устройства уже 16 кГц — сэмплы идут насквозь.
    fft: Option<Fft<f32>>,
    /// Входные сэмплы, ещё не составившие полный чанк ресемплера.
    pending: Vec<f32>,
    /// Выходной буфер одного чанка (размер из ресемплера).
    scratch: Vec<f32>,
    /// Задержка старта FFT в выходных сэмплах: выбрасываем её из начала потока.
    delay: usize,
}

impl StreamResampler {
    fn new(from: u32) -> Result<Self> {
        if from == TARGET_RATE {
            return Ok(Self { fft: None, pending: Vec::new(), scratch: Vec::new(), delay: 0 });
        }
        let fft = Fft::<f32>::new(
            from as usize,
            TARGET_RATE as usize,
            RESAMPLE_CHUNK,
            1,
            FixedSync::Both,
        )
        .map_err(|e| anyhow!("не удалось создать ресемплер {from} Гц → {TARGET_RATE} Гц: {e}"))?;
        let delay = fft.output_delay();
        let scratch = vec![0.0; fft.output_frames_max()];
        Ok(Self { fft: Some(fft), pending: Vec::new(), scratch, delay })
    }

    /// Добавляет моно-сэмплы с частотой устройства и дописывает готовые 16 кГц в `out`.
    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let Some(fft) = self.fft.as_mut() else {
            out.extend_from_slice(input);
            return;
        };
        self.pending.extend_from_slice(input);
        let need = fft.input_frames_next();
        let mut offset = 0;
        while self.pending.len() - offset >= need {
            let n = process_chunk(fft, &self.pending[offset..offset + need], &mut self.scratch);
            offset += need;
            // Срезаем начальную задержку FFT с первых чанков.
            let skip = self.delay.min(n);
            self.delay -= skip;
            out.extend_from_slice(&self.scratch[skip..n]);
        }
        self.pending.drain(..offset);
    }
}

/// Один чанк через rubato; возвращает число записанных выходных сэмплов.
fn process_chunk(fft: &mut Fft<f32>, input: &[f32], out: &mut [f32]) -> usize {
    let frames = out.len();
    let input = InterleavedSlice::new(input, 1, input.len()).expect("входной буфер: 1 канал");
    let mut out = InterleavedSlice::new_mut(out, 1, frames).expect("выходной буфер: 1 канал");
    fft.process_into_buffer(&input, &mut out, None)
        .expect("размеры буферов взяты из ресемплера")
        .1
}

/// Кадры 16 кГц → VAD (earshot) → конечный автомат сегментатора → сегменты в канал.
struct Vad {
    detector: Box<Detector>,
    /// Текущий неполный кадр (256 сэмплов).
    frame: [f32; FRAME],
    frame_len: usize,
    /// Сегментатор без детектора — его можно тестировать на синтетических score.
    segmenter: Segmenter,
}

impl Vad {
    fn new(tx: Sender<Event>) -> Self {
        Self {
            detector: Detector::default_boxed(),
            frame: [0.0; FRAME],
            frame_len: 0,
            segmenter: Segmenter::new(tx),
        }
    }

    /// Принимает 16 кГц сэмплы произвольными кусками, режет их на кадры по 256.
    /// Возвращает false, если приёмник сегментов закрыт (пора завершать поток).
    fn push_16k(&mut self, mut pcm: &[f32]) -> bool {
        while !pcm.is_empty() {
            let take = (FRAME - self.frame_len).min(pcm.len());
            self.frame[self.frame_len..self.frame_len + take].copy_from_slice(&pcm[..take]);
            self.frame_len += take;
            pcm = &pcm[take..];
            if self.frame_len == FRAME {
                self.frame_len = 0;
                if !self.on_frame() {
                    return false;
                }
            }
        }
        true
    }

    /// Один полный кадр: score от earshot и шаг сегментатора.
    fn on_frame(&mut self) -> bool {
        // Earshot ждёт значения в [-1, 1]; ресемплинг может чуть перескочить шкалу.
        let mut frame = self.frame;
        for s in &mut frame {
            *s = s.clamp(-1.0, 1.0);
        }
        let score = self.detector.predict_f32(&frame);
        self.segmenter.frame(frame, score)
    }
}

/// Конечный автомат сегментации речи по кадрам и score от VAD. Отделён от earshot,
/// чтобы его можно было тестировать на синтетических score.
struct Segmenter {
    /// Кольцо последних PRE_ROLL_FRAMES кадров до начала речи (Idle).
    preroll: VecDeque<[f32; FRAME]>,
    /// Кадры текущего сегмента (Speech).
    segment: Vec<[f32; FRAME]>,
    /// Идёт ли сейчас запись сегмента.
    active: bool,
    /// Кадров с score >= порога речи в текущем сегменте.
    voiced: usize,
    /// Кадров тишины (score < порога тишины) подряд в текущем сегменте.
    quiet: usize,
    /// Длина сегмента (в кадрах) до конца последнего громкого кадра.
    last_loud: usize,
    /// Сколько кадров сегмента уже отдано в `Event::Partial`.
    partial_at: usize,
    /// Оценка фонового шума (автокалибровка порогов по тишине).
    noise: f32,
    /// Канал событий для главного потока.
    tx: Sender<Event>,
}

impl Segmenter {
    fn new(tx: Sender<Event>) -> Self {
        Self {
            preroll: VecDeque::with_capacity(PRE_ROLL_FRAMES + 1),
            segment: Vec::with_capacity(MAX_SEGMENT_FRAMES),
            active: false,
            voiced: 0,
            quiet: 0,
            last_loud: 0,
            partial_at: 0,
            noise: NOISE_INIT,
            tx,
        }
    }

    /// Порог старта сегмента в Idle: следует за шумом комнаты.
    fn start_threshold(&self) -> f32 {
        (self.noise + START_OFFSET).clamp(START_MIN, START_MAX)
    }

    /// Порог речи в активном сегменте (score >= — voiced).
    fn speech_threshold(&self) -> f32 {
        (self.noise + SPEECH_OFFSET).clamp(SPEECH_MIN, SPEECH_MAX)
    }

    /// Порог тишины (score < — копим тишину); между порогами кадр нейтральный.
    fn silence_threshold(&self) -> f32 {
        (self.noise + SILENCE_OFFSET).clamp(SILENCE_MIN, SILENCE_MAX)
    }

    /// Обрабатывает очередной кадр с его score. Возвращает false, если канал закрыт.
    fn frame(&mut self, frame: [f32; FRAME], score: f32) -> bool {
        if !self.active {
            // Idle: копим пре-ролл; уверенно громкий кадр запускает сегмент.
            if score >= self.start_threshold() {
                // Сообщаем сразу: главный поток начнёт распознавать сегмент, пока человек говорит.
                if self.tx.send(Event::SpeechStarted).is_err() {
                    return false;
                }
                self.active = true;
                self.voiced = 1;
                self.quiet = 0;
                self.segment.clear();
                self.segment.extend(self.preroll.drain(..));
                self.segment.push(frame);
                self.last_loud = self.segment.len();
                // Первый снимок — сразу, не дожидаясь тишины.
                return self.send_partial();
            }
            // Автокалибровка по шуму комнаты: в тишине оценка тянется к текущему score,
            // пороги следуют за ней (тихий микрофон — чувствительнее, шумный — строже).
            let alpha = if score > self.noise { NOISE_ALPHA_UP } else { NOISE_ALPHA_DOWN };
            self.noise = (self.noise + (score - self.noise) * alpha).clamp(NOISE_MIN, NOISE_MAX);
            if self.preroll.len() == PRE_ROLL_FRAMES {
                self.preroll.pop_front();
            }
            self.preroll.push_back(frame);
            return true;
        }

        // Speech: копим кадры, считаем речь и тишину. Оценка шума в речи не меняется.
        self.segment.push(frame);
        let speech_th = self.speech_threshold();
        let silence_th = self.silence_threshold();
        if score >= speech_th {
            self.voiced += 1;
            self.quiet = 0;
            self.last_loud = self.segment.len();
        } else if score < silence_th {
            self.quiet += 1;
        }
        // Между порогами — нейтральный кадр: счётчики не меняются.

        if self.quiet >= SILENCE_FRAMES {
            // Конец по тишине: оставляем TAIL_MS после последнего громкого кадра.
            let keep = (self.last_loud + TAIL_FRAMES).min(self.segment.len());
            return self.finish(keep);
        }
        if self.segment.len() >= MAX_SEGMENT_FRAMES {
            // Достигли 8 с — отрезаем и отправляем как есть.
            return self.finish(self.segment.len());
        }
        // Пока человек говорит, раз в ~128 мс отдаём снимок сегмента для раннего распознавания.
        if self.segment.len() - self.partial_at >= PARTIAL_FRAMES {
            return self.send_partial();
        }
        true
    }

    /// Отправляет главному потоку снимок текущего сегмента (`Event::Partial`).
    /// Возвращает false, если канал закрыт.
    fn send_partial(&mut self) -> bool {
        self.partial_at = self.segment.len();
        let pcm = collect_frames(&self.segment);
        self.tx.send(Event::Partial(pcm)).is_ok()
    }

    /// Завершает сегмент: отправляет первые `keep` кадров в канал, если реальной
    /// речи набралось >= MIN_SPEECH_MS, иначе выбрасывает. Сбрасывает автомат в Idle.
    /// Возвращает false, если канал закрыт.
    fn finish(&mut self, keep: usize) -> bool {
        let keep = keep.min(self.segment.len());
        let pcm = if self.voiced >= MIN_SPEECH_FRAMES {
            Some(collect_frames(&self.segment[..keep]))
        } else {
            None
        };
        self.active = false;
        self.voiced = 0;
        self.quiet = 0;
        self.last_loud = 0;
        self.partial_at = 0;
        self.segment.clear();
        // Пре-ролл пуст: он был забран в сегмент при старте; Idle наберёт новый.
        match pcm {
            Some(pcm) => self.tx.send(Event::Segment(pcm)).is_ok(),
            None => true,
        }
    }
}

/// Склеивает кадры в один буфер 16 кГц.
fn collect_frames(frames: &[[f32; FRAME]]) -> Vec<f32> {
    let mut pcm = Vec::with_capacity(frames.len() * FRAME);
    for frame in frames {
        pcm.extend_from_slice(frame);
    }
    pcm
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Прогоняет сигнал 48 кГц через ресемплер кусками по 10 мс (как колбэки cpal).
    fn resample_48k(input: &[f32]) -> Vec<f32> {
        let mut r = StreamResampler::new(48_000).unwrap();
        let mut out = Vec::new();
        for chunk in input.chunks(480) {
            r.push(chunk, &mut out);
        }
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn resampler_passes_silence() {
        // Цифровая тишина не должна превращаться в шум (шум в микрофоне — реальный, не от FFT).
        let out = resample_48k(&vec![0.0; 48_000]);
        assert!(out.len() > 15_000, "len={}", out.len());
        assert!(rms(&out) < 1e-6, "rms={}", rms(&out));
    }

    #[test]
    fn resampler_keeps_sine() {
        let input: Vec<f32> = (0..48_000)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.3)
            .collect();
        let out = resample_48k(&input);
        let expected = 0.3 / 2f32.sqrt();
        assert!((rms(&out) - expected).abs() < 0.02, "rms={}", rms(&out));
        let zc = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        let freq = zc as f32 * 16_000.0 / out.len() as f32;
        assert!((freq - 440.0).abs() < 5.0, "freq={freq}");
    }

    fn tone(hz: f32) -> Vec<f32> {
        (0..16_000)
            .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / 16_000.0).sin() * 0.3)
            .collect()
    }

    #[test]
    fn filter_kills_hum_and_keeps_speech() {
        // Гул 50 Гц и гармоники 150/250/350/450 Гц должны давиться, речь (300 Гц, 1 кГц) — проходить.
        for hz in [50.0, 150.0, 250.0, 350.0, 450.0] {
            let input = tone(hz);
            let mut out = input.clone();
            PreFilter::new().process(&mut out);
            let ratio = rms(&out[2000..]) / rms(&input[2000..]);
            assert!(ratio < 0.1, "{hz} Гц: ratio={ratio:.3}");
        }
        for (hz, min_ratio) in [(300.0, 0.7), (1000.0, 0.95)] {
            let input = tone(hz);
            let mut out = input.clone();
            PreFilter::new().process(&mut out);
            let ratio = rms(&out[2000..]) / rms(&input[2000..]);
            assert!(ratio > min_ratio, "{hz} Гц: ratio={ratio:.3}");
        }
    }

    #[test]
    fn resampler_passthrough_16k() {
        // Если устройство уже 16 кГц, ресемплер не создаётся — сэмплы идут как есть.
        let mut r = StreamResampler::new(16_000).unwrap();
        let input: Vec<f32> = (0..1000).map(|i| (i % 50) as f32 / 50.0).collect();
        let mut out = Vec::new();
        r.push(&input, &mut out);
        assert_eq!(out, input);
    }

    // --- Сегментатор (Segmenter): синтетические кадры и score вместо earshot ---

    /// Кадр, все сэмплы которого равны `tag`: по значению видно, какие кадры попали в событие.
    fn tag_frame(tag: usize) -> [f32; FRAME] {
        [tag as f32; FRAME]
    }

    fn drain(rx: &Receiver<Event>) -> Vec<Event> {
        rx.try_iter().collect()
    }

    fn frames_in(ev: &Event) -> usize {
        match ev {
            Event::Partial(pcm) | Event::Segment(pcm) => pcm.len() / FRAME,
            Event::SpeechStarted => 0,
        }
    }

    fn segment_of(events: &[Event]) -> Option<&Vec<f32>> {
        events.iter().find_map(|e| match e {
            Event::Segment(pcm) => Some(pcm),
            _ => None,
        })
    }

    #[test]
    fn segmenter_starts_with_preroll_and_first_partial() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        // 20 кадров тишины: в пре-ролл попадут только последние PRE_ROLL_FRAMES.
        for i in 0..20 {
            assert!(s.frame(tag_frame(i), 0.1));
        }
        assert!(drain(&rx).is_empty());
        assert!(!s.active);

        // Громкий кадр запускает сегмент: SpeechStarted + Partial (пре-ролл + кадр).
        assert!(s.frame(tag_frame(100), 0.8));
        let ev = drain(&rx);
        assert_eq!(ev.len(), 2);
        assert!(matches!(&ev[0], Event::SpeechStarted));
        let Event::Partial(pcm) = &ev[1] else {
            panic!("ожидался Partial");
        };
        assert_eq!(pcm.len(), (PRE_ROLL_FRAMES + 1) * FRAME);
        assert_eq!(pcm[0], 4.0); // пре-ролл начался с кадра 20 - 16 = 4
        assert_eq!(*pcm.last().unwrap(), 100.0);
        assert!(s.active);
    }

    #[test]
    fn segmenter_partial_every_partial_frames() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        assert!(s.frame(tag_frame(0), 0.8)); // старт: Partial ушёл сразу
        drain(&rx);
        for i in 1..PARTIAL_FRAMES {
            assert!(s.frame(tag_frame(i), 0.8));
        }
        assert!(
            drain(&rx).is_empty(),
            "до PARTIAL_FRAMES новых снимков быть не должно"
        );
        assert!(s.frame(tag_frame(PARTIAL_FRAMES), 0.8));
        let ev = drain(&rx);
        assert_eq!(ev.len(), 1);
        assert_eq!(frames_in(&ev[0]), PARTIAL_FRAMES + 1);
    }

    #[test]
    fn segmenter_finishes_on_silence_with_tail() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        // 3 кадра пре-ролла и 12 громких (>= MIN_SPEECH_FRAMES).
        for i in 0..3 {
            assert!(s.frame(tag_frame(i), 0.1));
        }
        for i in 10..10 + 12 {
            assert!(s.frame(tag_frame(i), 0.8));
        }
        drain(&rx);
        // SILENCE_FRAMES - 1 тихих кадров: сегмент ещё жив.
        for i in 0..SILENCE_FRAMES - 1 {
            assert!(s.frame(tag_frame(100 + i), 0.1));
        }
        assert!(s.active);
        assert!(drain(&rx).iter().all(|e| matches!(e, Event::Partial(_))));
        // Последний тихий кадр закрывает сегмент.
        assert!(s.frame(tag_frame(999), 0.1));
        let ev = drain(&rx);
        let seg = segment_of(&ev).expect("ожидался Segment");
        // keep = последний громкий кадр (15-й) + TAIL_FRAMES.
        assert_eq!(seg.len(), (3 + 12 + TAIL_FRAMES) * FRAME);
        assert_eq!(seg[0], 0.0); // первый кадр пре-ролла
        assert_eq!(seg[(3 + 11) * FRAME], 21.0); // последний громкий кадр (тег 21)
        assert_eq!(*seg.last().unwrap(), 100.0 + (TAIL_FRAMES - 1) as f32); // хвост тишины
        assert!(!s.active);
    }

    #[test]
    fn segmenter_drops_short_speech() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        // Меньше MIN_SPEECH_FRAMES громких кадров — сегмент должен быть выброшен.
        for i in 0..MIN_SPEECH_FRAMES - 1 {
            assert!(s.frame(tag_frame(i), 0.8));
        }
        for i in 0..SILENCE_FRAMES {
            assert!(s.frame(tag_frame(100 + i), 0.1));
        }
        let ev = drain(&rx);
        assert!(
            segment_of(&ev).is_none(),
            "короткая речь не должна давать Segment"
        );
        assert!(!s.active);
    }

    #[test]
    fn segmenter_neutral_frames_do_not_count_as_silence() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        for i in 0..12 {
            assert!(s.frame(tag_frame(i), 0.8));
        }
        drain(&rx);
        // 0.4..0.5 — нейтральные кадры: ни речь, ни тишина, сегмент не закрывается.
        for i in 0..SILENCE_FRAMES * 2 {
            assert!(s.frame(tag_frame(200 + i), 0.45));
        }
        assert!(s.active);
        assert!(segment_of(&drain(&rx)).is_none());
        // А настоящая тишина (< 0.4) закрывает сегмент.
        for i in 0..SILENCE_FRAMES {
            assert!(s.frame(tag_frame(300 + i), 0.2));
        }
        assert!(!s.active);
        assert!(segment_of(&drain(&rx)).is_some());
    }

    #[test]
    fn segmenter_cuts_long_segment_at_max() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        let mut cuts = 0;
        for i in 0..MAX_SEGMENT_FRAMES {
            assert!(s.frame(tag_frame(i), 0.8));
            if i % 32 == 0 {
                for ev in drain(&rx) {
                    if matches!(&ev, Event::Segment(pcm) if pcm.len() == MAX_SEGMENT_FRAMES * FRAME) {
                        cuts += 1;
                    }
                }
            }
        }
        for ev in drain(&rx) {
            if matches!(&ev, Event::Segment(pcm) if pcm.len() == MAX_SEGMENT_FRAMES * FRAME) {
                cuts += 1;
            }
        }
        assert_eq!(cuts, 1, "на MAX_SEGMENT_FRAMES сегмент должен отрезаться один раз");
        assert!(!s.active);
    }

    #[test]
    fn segmenter_stops_when_receiver_closed() {
        let (tx, rx) = channel();
        drop(rx);
        let mut s = Segmenter::new(tx);
        // Тихие кадры не шлют событий — идут, пока канал не понадобился.
        assert!(s.frame(tag_frame(0), 0.1));
        // На старте речи отправить SpeechStarted некуда — просим поток завершиться.
        assert!(!s.frame(tag_frame(1), 0.8));
    }

    // --- Автокалибровка VAD по шуму комнаты ---

    #[test]
    fn segmenter_quiet_mic_gets_more_sensitive() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        // Тихая комната / тихий микрофон: score шума ~0.15; 3 секунды тишины.
        for i in 0..190 {
            assert!(s.frame(tag_frame(i % 50), 0.15));
        }
        assert!(s.noise < 0.22, "оценка шума должна опуститься: {}", s.noise);
        assert!(s.start_threshold() < 0.59, "порог старта: {}", s.start_threshold());
        // Слабоватая речь 0.58 раньше не дотянула бы до 0.65, а теперь запускает сегмент.
        assert!(s.frame(tag_frame(100), 0.58));
        let ev = drain(&rx);
        assert!(matches!(&ev[0], Event::SpeechStarted));
        assert!(s.active);
    }

    #[test]
    fn segmenter_noisy_room_gets_stricter() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        // Шумная комната: score шума ~0.45; 10 секунд тишины — оценка ползёт вверх.
        for i in 0..625 {
            assert!(s.frame(tag_frame(i % 50), 0.45));
        }
        assert!(s.noise > 0.42, "оценка шума должна подняться: {}", s.noise);
        assert!(s.start_threshold() > 0.75, "порог старта: {}", s.start_threshold());
        assert!(drain(&rx).is_empty());
        // 0.70 старый порог 0.65 бы пропустил, а подобранный — нет.
        assert!(s.frame(tag_frame(100), 0.70));
        assert!(!s.active);
        // Уверенная речь 0.86 запускает сегмент.
        assert!(s.frame(tag_frame(101), 0.86));
        assert!(s.active);
    }

    #[test]
    fn segmenter_noise_is_frozen_during_speech() {
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        let before = s.noise;
        // Громкая речь и нейтральные кадры внутри сегмента оценку шума не меняют.
        for i in 0..12 {
            assert!(s.frame(tag_frame(i), 0.8));
        }
        for i in 0..8 {
            assert!(s.frame(tag_frame(50 + i), 0.45));
        }
        assert_eq!(s.noise, before);
        for i in 0..SILENCE_FRAMES {
            assert!(s.frame(tag_frame(100 + i), 0.1));
        }
        assert!(!s.active);
        let _ = drain(&rx);
        // Снова Idle — оценка шума опять обновляется (вниз, к тишине).
        assert!(s.frame(tag_frame(200), 0.1));
        assert!(s.noise < before, "после речи шум снова оценивается: {}", s.noise);
    }

    #[test]
    fn segmenter_thresholds_are_clamped() {
        // Нулевой шум: оценка упирается в NOISE_MIN, пороги — в минимумы.
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        for _ in 0..2000 {
            assert!(s.frame(tag_frame(0), 0.0));
        }
        assert!((s.noise - NOISE_MIN).abs() < 1e-4, "noise={}", s.noise);
        assert_eq!(s.start_threshold(), START_MIN);
        assert_eq!(s.speech_threshold(), SPEECH_MIN);
        assert_eq!(s.silence_threshold(), SILENCE_MIN);
        drop(rx);

        // Шум 0.55: оценка упирается в NOISE_MAX, пороги — в максимумы.
        let (tx, rx) = channel();
        let mut s = Segmenter::new(tx);
        for _ in 0..4000 {
            // 0.55 ниже стартового порога 0.65, поэтому сегмент не начинается.
            assert!(s.frame(tag_frame(0), 0.55));
        }
        assert!((s.noise - NOISE_MAX).abs() < 1e-4, "noise={}", s.noise);
        assert_eq!(s.start_threshold(), START_MAX);
        assert_eq!(s.speech_threshold(), SPEECH_MAX);
        assert_eq!(s.silence_threshold(), SILENCE_MAX);
        assert!(drain(&rx).is_empty());
    }
}
