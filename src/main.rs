mod actions;
mod audio;
mod commands;
mod recognizer;
mod sound;
mod update;

use std::{
    env, process,
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use commands::{Command, Parsed};

/// Разобранные аргументы командной строки.
#[derive(Debug, PartialEq, Eq)]
enum Cli {
    /// Слушать микрофон и выполнять команды; модель распознавания — `model`.
    Listen { model: String },
    Help,
    Version,
    Test(Command),
    Wav { path: String, model: String },
    /// Проверить обновления и установить новую версию (`--force` — переустановить текущую).
    Update { force: bool },
}

fn main() {
    // Хвосты прошлого автообновления (voice-cmd.exe.old / .new) убираем при старте.
    update::cleanup_old();
    let args: Vec<String> = env::args().skip(1).collect();
    match parse_args(&args) {
        Ok(Cli::Listen { model }) => {
            if let Err(e) = listen(&model) {
                eprintln!("[voice-cmd] ошибка: {e:#}");
                process::exit(1);
            }
        }
        Ok(Cli::Help) => print_help(),
        Ok(Cli::Version) => println!("voice-cmd {}", update::current_version()),
        Ok(Cli::Wav { path, model }) => {
            if let Err(e) = transcribe_wav(&path, &model) {
                eprintln!("[voice-cmd] ошибка: {e:#}");
                process::exit(1);
            }
        }
        Ok(Cli::Test(cmd)) => match actions::perform(cmd) {
            Ok(()) => println!("ok"),
            Err(e) => {
                eprintln!("[cmd] {cmd:?} — ошибка: {e}");
                process::exit(1);
            }
        },
        Ok(Cli::Update { force }) => match update::check_and_install(update::current_version(), force)
        {
            Ok(Some(tag)) => println!("обновлено до {tag}; перезапустите voice-cmd"),
            Ok(None) => println!("установлена последняя версия {}", update::current_version()),
            Err(e) => {
                eprintln!("[update] ошибка: {e:#}");
                process::exit(1);
            }
        },
        Err(msg) => {
            eprintln!("[voice-cmd] {msg}");
            usage_error();
        }
    }
}

/// Разбирает аргументы (без имени программы). Err — текст ошибки для лога.
/// Глобальный флаг `--model ИМЯ` (или `--model=ИМЯ`) можно ставить в любом месте.
fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut model = recognizer::DEFAULT_MODEL.to_string();
    let mut rest: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_str();
        if s == "--model" {
            let val = it.next().ok_or("после --model нужно имя модели")?;
            model = val.clone();
        } else if let Some(val) = s.strip_prefix("--model=") {
            if val.is_empty() {
                return Err("пустое имя модели: --model=".into());
            }
            model = val.to_string();
        } else {
            rest.push(s);
        }
    }
    match rest.as_slice() {
        [] => Ok(Cli::Listen { model }),
        ["-h" | "--help" | "help"] => Ok(Cli::Help),
        ["-V" | "--version" | "version"] => Ok(Cli::Version),
        ["update"] => Ok(Cli::Update { force: false }),
        ["update", "--force"] => Ok(Cli::Update { force: true }),
        ["wav", path] => Ok(Cli::Wav {
            path: (*path).to_string(),
            model,
        }),
        // `test vol 50` — абсолютная громкость 0–100.
        ["test", "vol", pct] => {
            let n: u8 = pct
                .parse()
                .ok()
                .filter(|n| *n <= 100)
                .ok_or_else(|| format!("громкость должна быть числом 0–100: {pct}"))?;
            Ok(Cli::Test(Command::SetVolume(n)))
        }
        ["test", what] => test_command(what)
            .map(Cli::Test)
            .ok_or_else(|| format!("неизвестная команда test: {what}")),
        ["test", ..] => Err("не указана команда для test".into()),
        _ => Err(format!("неизвестные аргументы: {}", rest.join(" "))),
    }
}

/// Команда для `voice-cmd test <команда>`.
fn test_command(what: &str) -> Option<Command> {
    Some(match what {
        "pause" => Command::TogglePause,
        "stop" => Command::StopPlayback,
        "up" => Command::VolumeUp,
        "down" => Command::VolumeDown,
        "seek" => Command::SeekForward,
        "back" => Command::SeekBackward,
        "start" => Command::SeekStart,
        "next" => Command::NextTrack,
        "prev" => Command::PreviousTrack,
        "mute" => Command::ToggleMute,
        "fullscreen" => Command::ToggleFullscreen,
        "faster" => Command::SpeedUp,
        "slower" => Command::SpeedDown,
        "tabnext" => Command::TabNext,
        "tabprev" => Command::TabPrev,
        "desktop" => Command::ShowDesktop,
        "refresh" => Command::RefreshPage,
        "lock" => Command::LockPc,
        _ => return None,
    })
}

fn print_help() {
    println!("voice-cmd — голосовое управление плеером и звуком (Windows)\n");
    println!("  voice-cmd [--model ИМЯ]   слушать микрофон и выполнять команды");
    println!("      модели: gigaam-v4 (по умолчанию, русский+английский),");
    println!("      gigaam-v3-ctc (для слабых ПК: быстрее, чуть менее точно, без hotwords),");
    println!("      gigaam-v3, parakeet-ultra, whisper-turbo и другие из каталога wavo");
    println!("  voice-cmd test <команда>  проверить действие:");
    println!("      pause | stop | up | down | mute | seek | back | start | next | prev | fullscreen");
    println!("      faster | slower | tabnext | tabprev | desktop | refresh | lock");
    println!("  voice-cmd test vol <0-100>  выставить громкость");
    println!("  voice-cmd wav <файл.wav> [--model ИМЯ]  распознать WAV (16 кГц, моно, PCM16)");
    println!("  voice-cmd update [--force]  проверить и установить обновление с GitHub");
    println!("  voice-cmd -V | --version  показать версию");
    println!("  voice-cmd -h | --help     показать эту справку\n");
    println!("Команды принимаются только после слова-активатора «Рэм» (оно же в одной фразе:");
    println!("«Рэм, пауза»). Активация действует 5 с, после команды закрывается — это защищает");
    println!("от речи из фильмов и роликов. В одной фразе можно несколько команд:");
    println!("«Рэм, пауза и тише» — выполнятся обе по порядку.\n");
    println!("Голосовые команды:");
    println!("  «перемотай» / «назад»       ±10 с (стрелки ←/→ в активное окно)");
    println!("  «в начало»                  в начало ролика (клавиша 0: YouTube)");
    println!("  «пауза»                     play/pause");
    println!("  «стоп»                      стоп воспроизведения (медиа-клавиша stop)");
    println!("  «громче» / «тише»           громкость ±10%");
    println!("  «громкость на 50»           абсолютная громкость 0–100% (и «звук на 50»)");
    println!("  «выключи звук»              mute (вкл/выкл)");
    println!("  «следующий» / «предыдущий»  следующий / предыдущий трек или видео");
    println!("  «быстрее» / «медленнее»     скорость: Shift+. / Shift+, (YouTube)");
    println!("  «во весь экран»             полный экран (клавиша F: YouTube, VLC)");
    println!("  «следующая вкладка» / «предыдущая вкладка»  Ctrl+Tab / Ctrl+Shift+Tab");
    println!("  «сверни всё» / «на рабочий стол»  свернуть/показать окна (Win+D)");
    println!("  «обнови»                    обновить страницу (F5)");
    println!("  «заблокируй»                заблокировать ПК (Win+L)");
}

/// Отладочный режим: распознать WAV-файл (16 кГц, моно, PCM16) и показать текст и
/// разобранные команды, ничего не выполняя. Удобно проверять модель без микрофона.
fn transcribe_wav(path: &str, model: &str) -> anyhow::Result<()> {
    let mut reader = hound::WavReader::open(path).with_context(|| format!("открываю {path}"))?;
    let spec = reader.spec();
    anyhow::ensure!(
        spec.sample_rate == 16_000
            && spec.channels == 1
            && spec.bits_per_sample == 16
            && spec.sample_format == hound::SampleFormat::Int,
        "нужен WAV 16 кГц, моно, PCM16 (а тут {} Гц, {} кан., {} бит)",
        spec.sample_rate,
        spec.channels,
        spec.bits_per_sample
    );
    let pcm: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.map(|v| v as f32 / 32768.0))
        .collect::<Result<_, _>>()?;

    let recognizer = recognizer::Recognizer::load(model)?;
    let t = Instant::now();
    let text = recognizer.transcribe(&pcm)?;
    println!("«{}» ({} мс)", text.trim(), t.elapsed().as_millis());

    let parsed = commands::parse_with_wake(&text);
    if parsed.commands.is_empty() {
        if parsed.wake {
            println!("слово-активатор «Рэм», без команды");
        } else {
            println!("команда: нет");
        }
    } else {
        let list: Vec<String> = parsed.commands.iter().map(|c| format!("{c:?}")).collect();
        let note = if parsed.wake {
            "после «Рэм»"
        } else {
            "сработает после «Рэм»"
        };
        println!("команды: {} ({note})", list.join(", "));
    }
    Ok(())
}

fn usage_error() -> ! {
    print_help();
    process::exit(2);
}

fn listen(model: &str) -> anyhow::Result<()> {
    // Фоновая проверка обновлений: не блокирует старт, молчит при недоступной сети.
    update::spawn_background_check();
    let recognizer = recognizer::Recognizer::load(model)?;
    let events = audio::start()?;
    eprintln!("[voice-cmd] слушаю… Скажи «Рэм», затем команду (Ctrl+C — выход)");

    // Эхо своей команды приходит в первые ~0,3–0,6 с; 1 с хватает, а быстрые
    // следующие команды уже не теряются.
    const COOLDOWN: Duration = Duration::from_millis(1000);
    /// Сколько действует активация после слова «Рэм».
    const WAKE_WINDOW: Duration = Duration::from_secs(5);
    let mut last: Option<Instant> = None;
    // До какого момента команды принимаются без слова «Рэм» (после «Рэм»).
    let mut wake_until: Option<Instant> = None;
    let mut early = Early::new();
    // Текущее высказывание: сколько его команд уже выполнено по частичным снимкам
    // и не пропускаем ли его целиком (эхо команды, сказанной только что).
    let mut done = 0usize;
    let mut skip = false;

    while let Ok(event) = events.recv() {
        match event {
            audio::Event::SpeechStarted => {
                early.reset();
                done = 0;
                // Предыдущая команда только что выполнена — это эхо, высказывание пропускаем.
                skip = last.is_some_and(|t| t.elapsed() < COOLDOWN);
            }
            audio::Event::Partial(pcm) => {
                if skip {
                    continue;
                }
                let t = Instant::now();
                let text = match recognizer.transcribe(&pcm) {
                    Ok(text) => text,
                    Err(e) => {
                        eprintln!("[part] ошибка распознавания: {e}");
                        continue;
                    }
                };
                // Какие команды принимаем: с «Рэм» в этой же фразе или пока открыто окно.
                let (commands, wake) = accept(commands::parse_with_wake(&text), awake(wake_until));
                if wake {
                    wake_signal(&mut wake_until, WAKE_WINDOW);
                }
                // Ждём подтверждения следующей ещё не выполненной команды (2 из 3 снимков).
                if let Some(cmd) = early.push(commands.get(done).copied()) {
                    eprintln!(
                        "[rec] {:.1} с → «{}» ({} мс, раньше срока)",
                        pcm.len() as f32 / 16000.0,
                        text.trim(),
                        t.elapsed().as_millis()
                    );
                    execute(cmd, &mut last);
                    done += 1;
                }
            }
            audio::Event::Segment(pcm) => {
                early.reset();
                if skip {
                    skip = false;
                    continue;
                }
                let t = Instant::now();
                let text = match recognizer.transcribe(&pcm) {
                    Ok(text) => text,
                    Err(e) => {
                        eprintln!("[rec] ошибка распознавания: {e}");
                        continue;
                    }
                };
                eprintln!(
                    "[rec] {:.1} с → «{}» ({} мс)",
                    pcm.len() as f32 / 16000.0,
                    text.trim(),
                    t.elapsed().as_millis()
                );
                let (commands, wake) = accept(commands::parse_with_wake(&text), awake(wake_until));
                if wake {
                    wake_signal(&mut wake_until, WAKE_WINDOW);
                }
                // Выполняем то, что не успели по частичным снимкам, и остальные команды фразы.
                for &cmd in commands.iter().skip(done) {
                    execute(cmd, &mut last);
                }
                done = done.max(commands.len());
                if done > 0 {
                    // Команды этого высказывания выполнены — окно после «Рэм» закрываем.
                    wake_until = None;
                }
            }
        }
    }

    Err(anyhow!("поток захвата звука завершился"))
}

/// Что делать с разобранной фразой: какие команды принять и надо ли открыть окно «Рэм».
/// Без слова «Рэм» команды принимаются только при уже открытом окне (`awake`).
fn accept(parsed: Parsed, awake: bool) -> (Vec<Command>, bool) {
    let wake = parsed.wake;
    let commands = if wake || awake {
        parsed.commands
    } else {
        Vec::new()
    };
    (commands, wake)
}

/// Открыто ли окно после слова «Рэм».
fn awake(wake_until: Option<Instant>) -> bool {
    wake_until.is_some_and(|u| Instant::now() < u)
}

/// Открывает (или продлевает) окно активации после «Рэм».
/// Возвращает true, если окно открылось заново (до этого было закрыто).
fn open_wake(wake_until: &mut Option<Instant>, window: Duration) -> bool {
    let now = Instant::now();
    let was = wake_until.is_some_and(|u| now < u);
    *wake_until = Some(now + window);
    !was
}

/// «Рэм» услышан: открыть/продлить окно; при новом открытии — строка в лог и мягкий сигнал.
fn wake_signal(wake_until: &mut Option<Instant>, window: Duration) {
    if open_wake(wake_until, window) {
        eprintln!("[wake] «Рэм» — слушаю команду {} с", window.as_secs());
        sound::wake();
    }
}

/// Выполняет команду и при успехе ставит кулдаун (`last`).
fn execute(cmd: Command, last: &mut Option<Instant>) {
    match actions::perform(cmd) {
        Ok(()) => {
            *last = Some(Instant::now());
            eprintln!("[cmd] {cmd:?} — выполнено");
            sound::done();
        }
        Err(e) => eprintln!("[cmd] {cmd:?} — ошибка: {e}"),
    }
}

/// Подтверждение ранней команды по частичным снимкам речи: команда срабатывает, если
/// та же команда уже попадалась в одном из двух предыдущих снимков (2 из 3 подряд).
/// Так одиночное случайное срабатывание на обрывке слова не выполняет действие.
struct Early {
    recent: [Option<Command>; 2],
}

impl Early {
    fn new() -> Self {
        Self { recent: [None; 2] }
    }

    /// Забыть историю (начался новый сегмент речи или пришёл итоговый).
    fn reset(&mut self) {
        self.recent = [None; 2];
    }

    /// Добавляет результат очередного снимка; возвращает команду, если её пора выполнять.
    fn push(&mut self, parsed: Option<Command>) -> Option<Command> {
        if let Some(cmd) = parsed
            && self.recent.contains(&Some(cmd))
        {
            self.recent = [None; 2];
            return Some(cmd);
        }
        self.recent = [self.recent[1], parsed];
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_needs_two_of_three() {
        use Command::{VolumeDown as Down, VolumeUp as Up};

        // Два подряд одинаковых снимка — срабатывает на втором, потом история чиста.
        let mut e = Early::new();
        assert_eq!(e.push(Some(Up)), None);
        assert_eq!(e.push(Some(Up)), Some(Up));
        assert_eq!(e.push(Some(Up)), None);

        // Команда, мусор, снова она же — 2 из 3, выполняем.
        let mut e = Early::new();
        assert_eq!(e.push(Some(Up)), None);
        assert_eq!(e.push(None), None);
        assert_eq!(e.push(Some(Up)), Some(Up));

        // Разные команды и мусор — ничего не выполняем.
        let mut e = Early::new();
        assert_eq!(e.push(Some(Up)), None);
        assert_eq!(e.push(Some(Down)), None);
        assert_eq!(e.push(None), None);
        assert_eq!(e.push(Some(Up)), None);
        assert_eq!(e.push(Some(Down)), None);

        // Сброс забывает историю.
        let mut e = Early::new();
        assert_eq!(e.push(Some(Up)), None);
        e.reset();
        assert_eq!(e.push(Some(Up)), None);
    }

    #[test]
    fn wake_gate() {
        use Command::{TogglePause as Pause, VolumeDown as Down, VolumeUp as Up};
        let parsed = |wake: bool, cmds: &[Command]| Parsed { wake, commands: cmds.to_vec() };
        // Без «Рэм» и без открытого окна команды не принимаются.
        assert_eq!(accept(parsed(false, &[Up]), false), (vec![], false));
        // Окно уже открыто — команды принимаются без «Рэм», окно не открывается заново.
        assert_eq!(accept(parsed(false, &[Up, Down]), true), (vec![Up, Down], false));
        // «Рэм» без команды открывает окно.
        assert_eq!(accept(parsed(true, &[]), false), (vec![], true));
        assert_eq!(accept(parsed(true, &[]), true), (vec![], true));
        // «Рэм, пауза и тише» — все команды разом и флаг активации.
        assert_eq!(accept(parsed(true, &[Pause, Down]), false), (vec![Pause, Down], true));
        assert_eq!(accept(parsed(true, &[Pause]), true), (vec![Pause], true));
        // Мусор ничего не делает и окно не трогает.
        assert_eq!(accept(parsed(false, &[]), false), (vec![], false));
        assert_eq!(accept(parsed(false, &[]), true), (vec![], false));
    }

    #[test]
    fn wake_window_helpers() {
        // Пустое и прошедшее окно — не активны, будущее — активно.
        assert!(!awake(None));
        assert!(awake(Some(Instant::now() + Duration::from_secs(1))));
        assert!(!awake(Some(Instant::now() - Duration::from_millis(1))));

        // open_wake ставит окно примерно на now + window и сообщает о новом открытии.
        let mut w = None;
        assert!(open_wake(&mut w, Duration::from_secs(5)));
        let left = w.unwrap().duration_since(Instant::now());
        assert!(left <= Duration::from_secs(5) && left > Duration::from_secs(4), "left={left:?}");
        assert!(awake(w));

        // Повторный вызов при активном окне продлевает его, но это не новое открытие.
        let first = w.unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!open_wake(&mut w, Duration::from_secs(5)));
        assert!(w.unwrap() > first);

        // Истёкшее окно открывается заново.
        let mut w = Some(Instant::now() - Duration::from_millis(1));
        assert!(open_wake(&mut w, Duration::from_secs(5)));
        assert!(awake(w));
    }

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_parsing() {
        let listen = |m: &str| Ok(Cli::Listen { model: m.to_string() });
        let wav = |p: &str, m: &str| Ok(Cli::Wav { path: p.to_string(), model: m.to_string() });
        let def = recognizer::DEFAULT_MODEL;

        assert_eq!(parse_args(&a(&[])), listen(def));
        assert_eq!(parse_args(&a(&["-h"])), Ok(Cli::Help));
        assert_eq!(parse_args(&a(&["--help"])), Ok(Cli::Help));
        assert_eq!(parse_args(&a(&["help"])), Ok(Cli::Help));
        assert_eq!(parse_args(&a(&["wav", "file.wav"])), wav("file.wav", def));
        // Версия и обновление.
        assert_eq!(parse_args(&a(&["--version"])), Ok(Cli::Version));
        assert_eq!(parse_args(&a(&["-V"])), Ok(Cli::Version));
        assert_eq!(parse_args(&a(&["update"])), Ok(Cli::Update { force: false }));
        assert_eq!(parse_args(&a(&["update", "--force"])), Ok(Cli::Update { force: true }));
        assert!(parse_args(&a(&["update", "--nope"])).is_err());

        // Выбор модели: --model ИМЯ и --model=ИМЯ, в любом месте аргументов.
        assert_eq!(parse_args(&a(&["--model", "gigaam-v3-ctc"])), listen("gigaam-v3-ctc"));
        assert_eq!(parse_args(&a(&["--model=gigaam-v3-ctc"])), listen("gigaam-v3-ctc"));
        assert_eq!(
            parse_args(&a(&["--model", "gigaam-v3-ctc", "wav", "a.wav"])),
            wav("a.wav", "gigaam-v3-ctc")
        );
        assert_eq!(
            parse_args(&a(&["wav", "a.wav", "--model=gigaam-v3-ctc"])),
            wav("a.wav", "gigaam-v3-ctc")
        );

        // Все имена для `test <команда>` из справки.
        let all = [
            ("pause", Command::TogglePause),
            ("stop", Command::StopPlayback),
            ("up", Command::VolumeUp),
            ("down", Command::VolumeDown),
            ("seek", Command::SeekForward),
            ("back", Command::SeekBackward),
            ("start", Command::SeekStart),
            ("next", Command::NextTrack),
            ("prev", Command::PreviousTrack),
            ("mute", Command::ToggleMute),
            ("fullscreen", Command::ToggleFullscreen),
            ("faster", Command::SpeedUp),
            ("slower", Command::SpeedDown),
            ("tabnext", Command::TabNext),
            ("tabprev", Command::TabPrev),
            ("desktop", Command::ShowDesktop),
            ("refresh", Command::RefreshPage),
            ("lock", Command::LockPc),
        ];
        for (name, cmd) in all {
            assert_eq!(parse_args(&a(&["test", name])), Ok(Cli::Test(cmd)), "test {name}");
        }
        assert_eq!(parse_args(&a(&["test", "vol", "50"])), Ok(Cli::Test(Command::SetVolume(50))));
        assert_eq!(parse_args(&a(&["test", "vol", "0"])), Ok(Cli::Test(Command::SetVolume(0))));
        assert_eq!(parse_args(&a(&["test", "vol", "100"])), Ok(Cli::Test(Command::SetVolume(100))));

        // Ошибки разбора: без паники, с понятным текстом.
        assert!(parse_args(&a(&["test"])).is_err());
        assert!(parse_args(&a(&["test", "nope"])).is_err());
        assert!(parse_args(&a(&["test", "up", "extra"])).is_err());
        assert!(parse_args(&a(&["test", "vol"])).is_err());
        assert!(parse_args(&a(&["test", "vol", "150"])).is_err());
        assert!(parse_args(&a(&["test", "vol", "-5"])).is_err());
        assert!(parse_args(&a(&["test", "vol", "abc"])).is_err());
        assert!(parse_args(&a(&["wav"])).is_err());
        assert!(parse_args(&a(&["wav", "a", "b"])).is_err());
        assert!(parse_args(&a(&["unknown"])).is_err());
        assert!(parse_args(&a(&["--model"])).is_err());
        assert!(parse_args(&a(&["--model="])).is_err());
        assert!(parse_args(&a(&["test", "nope"])).unwrap_err().contains("nope"));
    }
}
