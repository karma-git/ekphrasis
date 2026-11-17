# Дизайн: Photo Codex для Mac (нативное GUI на Rust)

Основа: `requirements.md` этого спека. Ссылки вида «R6.3» — на его пункты,
«N1» — на нефункциональные требования.

## 1. Обзор

Добавляем в Rust-workspace (`rust/`) новый крейт `photo-codex-mac` — бинарник с окном на
[iced](https://github.com/iced-rs/iced) (рендер через wgpu/Metal). Он в одном процессе:

1. создаёт одно состояние `photo_codex::app::App` (как `photo-codex serve`);
2. запускает встроенный axum-сервер из `photo_codex::web` в своём tokio-рантайме;
3. рисует нативный интерфейс, который вызывает те же функции крейтов `pc-*`, что веб и CLI.

Окно и сервер делят один `App`. Поэтому у них общие `JobRegistry`, `PhotoLocks`,
`Styles` и `Batches` (R2.7). Формат `data/` и `styles/` не меняется (R12.1).

```mermaid
flowchart LR
  subgraph proc["Процесс Photo Codex.app"]
    UI["iced UI<br/>(главный поток)"]
    RT["tokio runtime<br/>(рабочие потоки)"]
    APP["App<br/>jobs · locks · styles · batches"]
    SRV["axum server<br/>127.0.0.1:PORT"]
    SVC["photo_codex::service<br/>(общие операции)"]
    BUS["Events<br/>(watch-каналы)"]
    UI -- Task::perform --> SVC
    SRV --> SVC
    SVC --> APP
    APP -- изменения --> BUS
    BUS -- Subscription --> UI
    RT --- SRV
  end
  Browser["Браузер"] --> SRV
  FS[("data/ styles/ models/")] <--> APP
  FSW["notify watcher"] -- внешние изменения --> BUS
  FS -.-> FSW
  APP -- codex exec --> Codex["Codex CLI"]
```

## 2. Ключевые решения

| Решение | Выбор | Почему |
|---|---|---|
| GUI-библиотека | iced 0.14, фичи `wgpu`, `image`, `canvas`, `tokio`, `advanced` | Чистый Rust, рисует на GPU, архитектура Elm (состояние → сообщение → обновление) хорошо ложится на экраны. Есть `canvas` для кропа и маски. |
| Где живёт логика | Новый модуль `photo_codex::service`; веб-обработчики и GUI вызывают его | Сейчас часть логики (превью, авто, умный кроп, экспорт, поиск людей, импорт) лежит в `web/*.rs`. Вынос убирает дубли и даёт побайтное совпадение (R7.9). |
| Обновление по событию | `tokio::sync::watch` счётчик поколений в `JobRegistry`, `Styles`, `Batches` + `notify` по `data/` и `styles/` | Без опроса раз в 1,5 с (R6.3, R11.3). Внешние изменения ловит наблюдатель файлов (R4.6). |
| Сервер внутри | Новая функция `web::serve_until(app, port, CancellationToken)` | Можно останавливать и запускать сервер без выхода (R2.4). Старая `serve` вызывает её с Ctrl+C. |
| Нативное меню macOS | крейт `muda` | iced не умеет системное меню. `muda` вешает `NSMenu` на приложение, события приходят в канал (N6). |
| Диалоги файлов | крейт `rfd` | Нативные `NSOpenPanel`/`NSSavePanel` (R1.2, R4.2, R8.2, R10.5). |
| Тема | крейт `dark-light`, проверка при старте и при фокусе окна | iced не следит за темой macOS сам (N4). |
| Настройки | `~/Library/Application Support/Photo Codex/settings.json` (serde_json) | Уже есть в зависимостях; не нужен новый формат. |
| Лог | `tracing` + `tracing-appender` в `~/Library/Logs/Photo Codex/app.log` | N10. Ротация по дням. |
| Упаковка | скрипт `rust/scripts/bundle-mac.sh` + `Info.plist` + `iconutil` + ad-hoc `codesign -s -` | Без сторонних упаковщиков. Подписи Apple нет (вне рамок). |
| Ресурсы для нового корня | `include_dir!` для `templates/`, `static/`, `presets.yaml` | Нужны серверу в новом корне (R1.3). |

## 3. Изменения существующего кода

Поведение веба, CLI и MCP не меняется (R12.2). Меняется только расположение кода.

### 3.1 `pc-core`

- `JobRegistry` получает поле `changes: watch::Sender<u64>` и метод
  `subscribe() -> watch::Receiver<u64>`. Счётчик растёт при `start`, каждой строке
  `JobCtx::log`, завершении задачи, `set_current`, `delete`. `JobCtx` хранит клон отправителя.
- `JobRegistry::running() -> Vec<String>` — id фото с задачей в статусе `Running`
  (нужно для R2.8 и R1.4).

### 3.2 `pc-styles`

- `Styles` и `Batches` получают такой же счётчик `watch::Sender<u64>` и `subscribe()`.
  Растёт при `log`, смене статуса стиля, изменении элемента пакета.
- `Batches::running() -> Vec<String>` — id незавершённых пакетов.

### 3.3 `photo-codex` (библиотека)

Новые модули:

- `service.rs` — общие операции. Сигнатуры:

```rust
pub fn import_paths(app: &App, paths: &[PathBuf]) -> Result<Vec<UploadResult>>;
pub fn preview_rgba(app: &App, pid: &str, n: u32, adj: &Adj) -> Result<RgbaImage>;   // ≤1600 px
pub fn auto_adj(app: &App, pid: &str, n: u32) -> Result<Adj>;
pub fn smart_crop(app: &App, pid: &str, n: u32, ops: &Ops, aspect: f64) -> Result<Crop>;
pub fn apply_tools(app: &App, pid: &str, n: u32, ops: &Ops) -> Result<PhotoMeta>;
pub fn export(app: &App, pid: &str, n: u32, fmt: Format, q: u8, max_side: Option<u32>) -> Result<Vec<u8>>;
pub fn people(app: &App, pid: &str, n: u32) -> Result<Vec<PersonInstance>>;          // рамка + маска
pub fn start_erase(app: &App, pid: &str, req: EraseRequest) -> Result<JobRef>;
pub fn start_background(app: &App, pid: &str, req: BackgroundRequest) -> Result<JobRef>;
pub fn apply_style(app: &App, sid: &str, photos: &[String], new_files: &[PathBuf], from_original: bool) -> Result<String>; // id пакета
```

  Тела переносятся из `web/tools.rs`, `web/masks.rs`, `web/routes.rs` (upload),
  `web/styles.rs` (apply). Обработчики веба становятся тонкими: разбор формы → вызов
  `service` → шаблон. CLI-команды, которые дублируют те же шаги, тоже вызывают `service`.
- `doctor.rs` — перенос проверок из `cli/doctor.rs`: `pub fn checks(app: &App) -> Vec<Check>`
  с полями `name`, `ok`, `required`, `detail`, `hint`. CLI печатает их как раньше,
  GUI показывает списком (R3.1, R3.2). `hint` — текст «что сделать».
- `web::serve_until(app: App, port: u16, stop: CancellationToken) -> Result<ServerHandle>`.
  Биндит `127.0.0.1:port` до возврата (ошибка «порт занят» видна сразу, R2.5),
  затем запускает `axum::serve` в задаче tokio. `ServerHandle { addr, join }`.
  Существующая `serve` = `serve_until` + отмена по Ctrl+C.

### 3.4 Окружение процесса (R3.4)

Функция `photo_codex_mac::env::fix_path()` при старте, до создания `App`:

1. берёт `PATH` из `/bin/zsh -l -c 'printf %s "$PATH"'` (тайм-аут 2 с; при ошибке пропускает);
2. добавляет `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, если их нет;
3. ставит итог в `PATH` процесса.

Поиск Python не меняется: `PHOTO_CODEX_PYTHON` → `.venv` корня → `python3` (`pc_codex::python::detect`).

## 4. Крейт `photo-codex-mac`

```
rust/crates/photo-codex-mac/
  Cargo.toml
  assets/icon.png            1024×1024, из него собирается .icns
  assets/Info.plist
  src/
    main.rs                  логирование, fix_path, настройки, single instance, iced::application
    settings.rs              Settings { root, port, autostart_server }, load/save
    instance.rs              один экземпляр
    env.rs                   fix_path
    bootstrap.rs             выбор и подготовка корня, встроенные ресурсы
    server.rs                ServerCtl: start/stop/status
    events.rs                Subscription из watch-каналов, notify и меню
    menu.rs                  muda-меню и его id
    theme.rs                 палитра, светлая/тёмная, стили виджетов
    cache.rs                 кэш миниатюр и превью
    app.rs                   State, Message, update, view, маршрутизация экранов
    screens/
      gallery.rs             R4
      photo/mod.rs           R5 — экран фото, лента версий, вкладки
      photo/viewer.rs        зум/панорама, «оригинал»
      photo/codex.rs         R6
      photo/tools.rs         R7
      photo/crop.rs          canvas-виджет рамки кропа
      photo/erase.rs         R9
      photo/mask.rs          canvas-виджет кисти и людей
      export.rs              R8, модальное окно
      styles.rs              R10, список и создание
      style.rs               R10, экран стиля
      batch.rs               R11
      settings.rs            R1.4, R2, R3
      upload_report.rs       R4.3
  tests/
```

Зависимости: `photo-codex` (lib), `pc-*`, `iced`, `muda`, `rfd`, `dark-light`, `notify`,
`include_dir`, `tracing`, `tracing-subscriber`, `tracing-appender`, `fs2`, `tokio`,
`tokio-util`, `image`, `serde`, `serde_json`, `anyhow`, `directories`.

### 4.1 Старт

```mermaid
sequenceDiagram
  participant M as main
  participant I as instance
  participant B as bootstrap
  participant S as ServerCtl
  participant U as iced
  M->>M: tracing → ~/Library/Logs/Photo Codex/app.log
  M->>I: захватить сокет
  alt уже запущено
    I-->>M: отправить "activate" и выйти
  end
  M->>M: env::fix_path()
  M->>B: settings.root?
  alt корня нет
    B->>U: экран «Выберите папку» (rfd)
  end
  B->>B: ensure_dirs + копия встроенных ресурсов
  B->>B: App::new(root), лок data/.photo-codex-gui.lock
  M->>S: start(port) если autostart_server
  M->>U: галерея
```

### 4.2 Один экземпляр (R1.6)

Unix-сокет `~/Library/Application Support/Photo Codex/instance.sock`.
Первый процесс слушает его. Второй подключается, пишет `activate\n` и выходит с кодом 0.
Первый по сообщению делает `window::gain_focus`. Если подключиться нельзя, а файл есть,
он устарел: удаляем и слушаем сами. При запуске из Finder macOS сам не даёт открыть второй
экземпляр; сокет нужен для запуска бинарника напрямую.

### 4.3 Корень (R1.2–R1.4, R12.3)

- `bootstrap::prepare(root)`: `Root::ensure_dirs()`; для `templates/`, `static/`,
  `presets.yaml` — если в корне нет, пишет встроенную копию из `include_dir!`.
  Существующие файлы не трогает.
- Лок `data/.photo-codex-gui.lock` (`fs2::try_lock_exclusive`). Не взяли → баннер
  «На этой папке уже работает другое окно Photo Codex». Работа не блокируется.
- Если порт сервера занят и `GET http://127.0.0.1:PORT/` отвечает HTML с «Photo Codex» —
  баннер «На порту PORT уже работает сервер Photo Codex. Не запускайте два сервера на одних данных».
- Смена корня: если `jobs.running()` или `batches.running()` не пусты — диалог
  «Идут задачи: N. Дождаться / Отменить и сменить / Не менять». Затем сервер
  останавливается, создаётся новый `App`, сервер запускается снова.

### 4.4 Сервер (R2)

```rust
pub enum ServerStatus { Stopped, Starting, Running(SocketAddr), Failed(String) }
pub struct ServerCtl { rt: tokio::runtime::Handle, stop: Option<CancellationToken>, status: ServerStatus }
```

- `start(app, port)` → `web::serve_until`. Ошибка bind → `Failed("Порт 8765 занят")`.
- `stop()` отменяет токен и ждёт `join` до 3 с. Задачи в `JobRegistry` и `Batches`
  живут в своих потоках и не зависят от сервера (R2.6).
- Строка состояния внизу окна всегда видна: точка цвета + текст + кнопки (R2.3, R2.4).
- «Открыть в браузере»: `open http://127.0.0.1:PORT` через `std::process::Command`.

### 4.5 Выход (R2.8)

`iced::window::Settings { exit_on_close_request: false }`. На `CloseRequested` и Cmd+Q:
если задач нет — выход. Иначе модальное окно: «Дождаться» (выход после последней задачи,
окно показывает прогресс), «Отменить и выйти» (`jobs.cancel` + `batches.cancel`
для всех, ждать до 5 с), «Не выходить».

## 5. Модель интерфейса

### 5.1 Состояние и сообщения

```rust
struct State {
    ctx: Ctx,                      // App, Settings, ServerCtl, кэш, тема
    screen: Screen,
    modal: Option<Modal>,          // экспорт, подтверждения, отчёт импорта, выход
    banners: Vec<Banner>,          // ошибки и предупреждения
}
enum Screen { Pick, Gallery(Gallery), Photo(PhotoScreen), Styles(StylesScreen),
              Style(StyleScreen), Batch(BatchScreen), Settings(SettingsScreen) }
enum Message { Nav(Route), Gallery(gallery::Msg), Photo(photo::Msg), ...,
               Changed(Source), Menu(MenuId), Server(ServerMsg), Theme(Theme), Tick }
```

Каждый экран — модуль с `Msg`, `update(&mut self, &Ctx, Msg) -> Task<Message>` и `view(&self, &Ctx) -> Element`.
Вся тяжёлая работа — `Task::perform(spawn_blocking(...))` в рабочем потоке (N1).
В `update` нет ввода-вывода и декодирования.

### 5.2 События (R4.6, R6.3, R10.7, R11.3)

`events::subscription(ctx)` объединяет:

- `JobRegistry::subscribe()`, `Styles::subscribe()`, `Batches::subscribe()` →
  `Message::Changed(Jobs|Styles|Batches)`, не чаще 30 раз в секунду (склейка);
- `notify` по `data/` и `styles/` (рекурсивно, склейка 300 мс) → `Changed(Disk)`;
- события `muda` → `Message::Menu`;
- сокет экземпляра → `Message::Activate`.

На `Changed` экран перечитывает только своё: галерея — `list_photos()` (метаданные, без картинок),
экран фото — `load_meta(pid)` и снимок своей задачи. Экран фото держит `JobRef`, полученный
при старте задачи, поэтому видит лог и итог, даже если веб уже вызвал `remove_finished`.

### 5.3 Кэш картинок (R4.5, N2, N3)

- Миниатюры 320 px (по длинной стороне), JPEG q85, на диске
  `~/Library/Caches/Photo Codex/thumbs/<pid>/<file>-<mtime>.jpg`. Не в `data/`,
  чтобы не менять формат данных.
- Генерация в пуле из `available_parallelism() - 1` потоков, по очереди видимых карточек.
- В памяти: LRU `image::Handle` миниатюр на 2000 штук, превью экрана фото — LRU на 8 штук.
- Превью для экрана фото: длинная сторона = физическая ширина окна × 2, но не больше 4096.
  Полный размер декодируется, только когда зум больше «Вписать», и тоже кэшируется (1 штука).
- JPEG-превью декодируется с уменьшением через системный ImageIO и переводится в sRGB RGBA.
  Это исключает полный RGB-буфер 24 Мп и держит лимит N2. При ошибке ImageIO и для других
  форматов используется `image` с `zune-jpeg`; полный размер также остаётся на `image`.

## 6. Экраны

### 6.1 Галерея (R4)

Сетка `responsive` + `scrollable` с ленивой отрисовкой: строятся только видимые ряды ± 2.
Карточка: миниатюра, имя, «N правок», «⏳» если `jobs.photo_busy`. Выделение: клик открывает,
Cmd+клик / Shift+клик выделяет, Cmd+A — всё. Панель выделения: выбор стиля, «от оригинала»,
«Применить стиль к выбранным». Перетаскивание файлов: событие окна `FileDropped` → импорт.
Импорт: `service::import_paths` в рабочем потоке → модальный отчёт (R4.3).

### 6.2 Экран фото (R5)

Слева просмотрщик и лента версий, справа панель 380 px с вкладками
«✦ Codex», «✂ Инструменты», «🧽 Стереть и фон». Над фото: имя, «версия vN (текущая)»,
«Продолжить от vN», «Экспорт…», «Удалить».

`viewer.rs` — свой виджет на `canvas` (или `shader` при необходимости скорости):
масштаб вокруг курсора (колесо, щипок `PinchGesture`), перетаскивание, двойной клик —
«Вписать» ↔ «100 %». «⇆ оригинал» и пробел подменяют показанное изображение на v0,
пока нажаты (R5.3). Занятость фото (`jobs.photo_busy`) отключает «Продолжить» и «Удалить»
с подсказкой «Фото сейчас обрабатывается — подождите» (R5.6). Ошибка `Busy` от
`set_current`/`delete` показывает тот же текст.

### 6.3 Codex (R6)

История строится из `meta.versions` ветки, как в `photo.html`. Пресеты — `Root::presets()`.
Отправка — `App::start_edit(pid, prompt, Some(shown.n))`. Пока задача `Running`:
лог (последние 200 строк, автопрокрутка), секундомер (подписка `time::every(1s)` только
пока задача идёт), кнопка «Остановить» → `jobs.cancel(pid)` (R6.4). `Done` → перечитать мету,
показать `job.n` (R6.5). `Error` → баннер с `job.message`, текст поля не стирается (R6.6).

### 6.4 Инструменты (R7)

Состояние вкладки = `pc_imaging::ops::Ops` (те же поля, что JSON веба).

- `crop.rs`: canvas поверх просмотрщика. Рамка с 8 ручками, перетаскивание и изменение
  размера, удержание пропорции. Поворот на угол `rot_quarter*90 + straighten`; рамка
  ограничивается вписанным прямоугольником из `pc_imaging::geometry::inscribed_rect` —
  это перенос логики `static/tools.js` (функции границ рамки) в Rust с теми же формулами.
- Ползунки — `slider` с диапазонами из `_tools.html`; двойной клик (два `on_press` за 300 мс)
  сбрасывает в 0.
- Предпросмотр: при изменении ползунка ставится запрос `service::preview_rgba` с `adj`.
  Одновременно максимум один расчёт; если пришло новое значение во время расчёта,
  считаем только последнее (дебаунс без задержки). Результат — `Handle::from_rgba` (R7.5).
- «Авто» → `service::auto_adj`; «✨ Умный кроп» → `service::smart_crop`; «Применить» →
  `service::apply_tools` (R7.8, R7.9).

### 6.5 Экспорт (R8)

Модальное окно: формат, качество 1–100 (92), длинная сторона (пусто = как есть, ≥16).
«Сохранить…» → `rfd::AsyncFileDialog::save_file` с именем `<имя>_v<N>.<ext>` →
`service::export` → запись файла. «Показать исходный файл» → `open -R <путь версии>`.

### 6.6 Стереть и фон (R9)

- `mask.rs`: canvas; маска хранится как `GrayImage` в размере превью; штрихи — список
  ломаных с радиусом и режимом (кисть/ластик) для отмены (Cmd+Z). Кольцо-курсор рисуется
  на canvas. Перед отправкой маска масштабируется до `service::source_size`
  (как в `erase.js`) и кодируется в PNG.
- «👥 Найти людей» → `service::people` → экземпляры с рамкой и маской. Наложение раскрашено;
  выбор по правилам веба (главный не выбран, остальные выбраны, невыбранные вычитаются из маски).
  Режим «👆 Люди»: клик попадает в маску экземпляра → переключение.
- Заливка: LaMa / Codex (+ подсказка) → `service::start_erase`. Фон: прозрачный / цвет
  (`color_picker` на iced) / размытие → `service::start_background`. Обе операции — обычные
  задачи `JobRegistry`, вывод как во вкладке Codex.
- Загрузка моделей (R9.6): `pc_masks::runtime::ensure_model` пишет в лог строки прогресса;
  вкладка показывает последнюю строку и полосу по процентам из неё. При открытии вкладки —
  `segmenter.warm()` в рабочем потоке.

### 6.7 Стили и пакеты (R10, R11)

- Список: `root.list_styles()` с режимом и статусом. Создание из текста — форма «Название»
  + многострочное поле + пресеты → `styles.create_text` и запуск компиляции.
  «Сохранить как стиль» на экране фото → `styles.create_photo`.
- Экран стиля повторяет `style.html`: эталоны, `style_test.png`, шаги, источник (ссылка на фото),
  выбор режима (`styles.set_kind`, доступность как в шаблоне), LUT (`styles.bake_lut`,
  сохранение `.cube` через `rfd`), настройки генеративного стиля (`styles.set_settings`),
  «Перекомпилировать», «Удалить», живой лог компиляции (`styles.log_lines`).
- Пакеты: `service::apply_style` → экран пакета: список элементов `batches.get(id)`
  со статусом, логом и миниатюрой результата. Ограничение 2 параллельных Codex — внутри `Batches`
  (R11.4).

### 6.8 Настройки (R1.4, R2, R3)

Корень (кнопка «Сменить…»), порт (1024–65535), «Запускать сервер при старте» (вкл.),
раздел «Окружение»: список `doctor::checks` с ✓/✗ и подсказкой, кнопка «Проверить снова».
Без `codex` (`which::which("codex")` не нашёл) флаг `ctx.codex_ok = false` отключает Codex-кнопки
с подсказкой «Codex CLI не найден — см. Настройки → Окружение» (R3.3).

## 7. Вид (N4–N6)

- `theme.rs`: две палитры iced (`Palette`) — светлая и тёмная, акцент `#7C5CFF`
  (близкий к вебу), фон тёмной `#141416`, карточки `#1E1E22`, скругления 10 px,
  шрифт системный (SF Pro через `Font::DEFAULT`). Стили кнопок: primary, secondary, danger, chip.
- Тема берётся из `dark_light::detect()` при старте и на `window::Event::Focused`.
- Окно: `titlebar_transparent`, `fullsize_content_view` (macOS-настройки iced/winit),
  минимум 1000×680.
- Тексты кнопок и сообщений берутся из шаблонов веба один в один (N5).
- Меню `muda`: «Photo Codex» (О программе, Настройки… Cmd+,, Выйти Cmd+Q),
  «Файл» (Открыть фото… Cmd+O, Экспорт… Cmd+E), «Правка» (Отменить Cmd+Z, Выбрать все Cmd+A),
  «Вид» (Галерея Cmd+1, Стили Cmd+2), «Сервер» (Запустить, Остановить, Открыть в браузере).

## 8. Ошибки (N9)

- Все вызовы `service`/`pc-*` возвращают `pc_core::Result`. Ошибка → `Banner { text, kind }`
  вверху экрана, закрывается крестиком или через 8 с. `Error::Busy` показывает
  `BUSY_MESSAGE` («Фото сейчас обрабатывается — подождите»).
- Паника в рабочем потоке ловится `spawn_blocking` (`JoinError`) → баннер «Внутренняя ошибка»,
  стек — в лог. Окно и сервер продолжают работать.
- Ошибки сервера (bind, падение задачи axum) → `ServerStatus::Failed(текст)`.
- Все ошибки пишутся в `app.log` через `tracing::error!`.

## 9. Упаковка (R1.1)

`rust/scripts/bundle-mac.sh`:

1. `cargo build --release -p photo-codex-mac --target aarch64-apple-darwin`;
2. собирает `target/bundle/Photo Codex.app/Contents/{MacOS,Resources}`;
3. `Info.plist`: `CFBundleIdentifier=dev.photocodex.app`, `LSMinimumSystemVersion=13.0`,
   `NSHighResolutionCapable=true`, `CFBundleDocumentTypes` для PNG/JPEG/WebP
   (перетаскивание на иконку);
4. `.icns` из `assets/icon.png` через `sips` и `iconutil`;
5. `codesign --force --deep -s - "Photo Codex.app"`.

`ort` (ONNX Runtime) уже линкуется статически через `download-binaries`, отдельные dylib не нужны.
Скрипт проверяет это: `otool -L` не должен показывать `libonnxruntime`.

## Дополнение от 2026-11-17: язык, HEIC и Instagram

- `photo-codex-mac::i18n` читает `CFLocaleCopyPreferredLanguages` до создания окна
  и родного меню. `ru` использует русские строки, остальные языки — английские.
  Переводятся строки окна и меню; пользовательские данные сохраняют исходный текст.
  Пакет объявляет `en` и `ru` в `CFBundleLocalizations`.
- `pc-core::upload` распознаёт контейнер HEIF по сигнатуре `ftyp`, проверяет размеры
  через `sips`, затем конвертирует во временный PNG. Дальше работает прежний импорт
  с проверкой числа пикселей и ориентации. Входной файл не изменяется.
- `screens::instagram` открывается из галереи. Черновик хранит идентификаторы фото
  и номера версий, общий формат, порядок, относительные координаты кадра и подпись.
  Черновики записываются атомарно в `<root>/instagram/<id>.json`.
- Предпросмотр строится в рабочем потоке, запросы ползунков объединяются.
  Асинхронные ответы помечены токеном окна поста: ответ закрытого поста игнорируется.
- Экспорт последовательно декодирует выбранные версии и создаёт JPEG качества 95
  с размером 1080×1350 либо 1080×1080, `caption.txt` и `post.json`.
  Набор сначала пишется во временную папку рядом с местом экспорта,
  затем переименовывается целиком. Исходники и версии не перезаписываются.
- Подпись генерирует существующий `CodexRunner` в режиме `read-only` с отдельной
  временной рабочей папкой и выбранными изображениями. Отмена и закрытие поста
  посылают `CancellationToken`. Реальные вызовы не выполняются в тестах.

## 10. Тестирование

| Уровень | Что | Как |
|---|---|---|
| Юнит `pc-core`, `pc-styles` | счётчик изменений растёт на start/log/finish/set_current/delete; `running()` | `cargo test -p pc-core -p pc-styles` |
| Юнит `photo-codex` | `service::*` даёт те же байты, что старые обработчики (фикстуры `rust/tests/fixtures`) | сравнение с ответами веба до переноса |
| Регрессия | все существующие тесты веба, CLI, MCP проходят без правок ожиданий | `cargo test --workspace` |
| Сервер | `serve_until`: старт, занятый порт → ошибка, стоп по токену, задача переживает стоп | тест на `127.0.0.1:0` и занятом порту |
| GUI-логика | `update` экранов на фейковом `App` (`with_dependencies` + `FakeRunner` + фейковый `Segmenter`): правка → лог → новая версия; отмена; занятость; импорт; выход с задачами | `iced::Task` не исполняется, проверяется состояние и выданные задачи |
| Виджеты | геометрия рамки кропа против формул `tools.js`; растр маски и масштаб к исходнику | чистые функции, таблица случаев |
| Окружение | `fix_path` добавляет каталоги; `bootstrap::prepare` не перетирает файлы | временные каталоги |
| Скорость | открытие 24 Мп ≤ 300 мс, предпросмотр ползунка ≤ 100 мс, галерея 1000 фото | `cargo bench`-подобный тест в `--release`, игнорируемый по умолчанию (`#[ignore]`) |
| Ручной прогон | `bundle-mac.sh`, запуск из Finder, все экраны, браузер параллельно | чек-лист в последней задаче |

Проверки каждой задачи: `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`,
`cargo test --workspace`.
