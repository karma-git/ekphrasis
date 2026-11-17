# Design: Photo Codex на Rust с CLI и MCP

Основано на утверждённом `requirements.md`. Решения: язык Rust, Python остаётся только для кода,
который пишет Codex, веб переносится целиком.

## 1. Структура

Cargo workspace в `rust/` рядом с Python-кодом. Один бинарник `photo-codex`.

```
rust/
  Cargo.toml                 # workspace, edition 2021, общие версии зависимостей
  crates/
    pc-core/                 # хранилище, версии, блокировки, задачи, пресеты
    pc-imaging/              # ручные инструменты, цвет, LUT, экспорт (замена tools.py, color.py)
    pc-masks/                # ONNX-модели: люди, объект, LaMa (замена masks.py)
    pc-codex/                # запуск Codex CLI, промпты, style.py (замена codex_runner.py)
    pc-styles/               # стили, компиляция, пакеты, QA (замена styles.py)
    photo-codex/             # бинарник: serve | CLI | mcp
      src/main.rs            # clap
      src/web/               # axum-маршруты (замена app.py и роутеров)
      src/cli/               # команды R3
      src/mcp/               # MCP-сервер R4
  tests/fixtures/            # эталонные фото и meta.json из Python-версии
```

Зависимости вниз по стрелкам, циклов нет:

```
photo-codex -> pc-styles -> pc-codex -> pc-core
            -> pc-masks  -> pc-imaging -> pc-core
```

| Python | Rust | Библиотека |
|---|---|---|
| FastAPI + Uvicorn | axum + tokio | `axum`, `tower-http` (static) |
| Jinja2 | minijinja | `minijinja`, `minijinja-contrib` (pycompat, truncate) |
| python-multipart | axum multipart | `axum` feature `multipart` |
| Pillow | image | `image` 0.25, `fast_image_resize`, `kamadak-exif`, `imageproc` |
| numpy | ndarray / срезы `f32` | `ndarray` |
| onnxruntime | ort | `ort` 2.x, CPU, `download-binaries` |
| PyYAML | serde_yaml | `serde_yaml` |
| urllib (модели) | ureq | `ureq` |
| subprocess (Codex) | tokio::process | `tokio` |
| — CLI | clap | `clap` derive |
| — MCP | rmcp | `rmcp` (официальный Rust SDK), transport stdio |

## 2. pc-core: хранилище и совместимость (R1)

Пути: корень проекта задаётся `--root` или `PHOTO_CODEX_ROOT`, по умолчанию текущий каталог.
Внутри те же `data/`, `styles/`, `models/`, `presets.yaml`, `templates/`, `static/`.

`meta.json` описан структурами serde. Неизвестные поля сохраняются, чтобы Python-версия их не потеряла:

```rust
struct PhotoMeta {
    id: String, name: String, created: f64, size: (u32, u32), current: u32,
    versions: Vec<Version>,
    #[serde(flatten)] extra: serde_json::Map<String, Value>,
}
struct Version {
    n: u32, file: String, parent: Option<u32>,
    prompt: Option<String>, reply: String, created: f64,
    #[serde(default)] seconds: Option<u64>,
    #[serde(flatten)] extra: serde_json::Map<String, Value>,  // style, mode, attempts, ops…
}
```

`style.meta.json` устроен так же: `StyleMeta` с полями `id, name, created, status, kind, brief, summary,
steps, ref_before, ref_after, settings` и `extra`.

Запись как в `core.write_json`: JSON с отступом 2, UTF-8 без `\u`-экранирования, через `<file>.tmp` и `rename`.

Функции переносятся один в один: `version_chain` (ошибка на цикл, дубль, нет родителя), `next_version_n`,
`add_version`, `import_upload` (EXIF-поворот, RGB/RGBA, `v0.jpg` для JPEG, иначе `v0.png`,
JPEG quality 95, защита от «бомбы» лимитом 89 478 485 пикселей (`MAX_IMAGE_PIXELS` Pillow, предупреждение в Python считается отказом)), `list_photos`, `list_styles`.
ID: 12 hex-символов из UUID v4. Проверка ID: только `[0-9a-zA-Z]`.

### Блокировки

Python держит блокировки только в памяти. В Rust веб, CLI и MCP могут работать одновременно,
поэтому блокировка двухуровневая:

1. В процессе: `DashMap<String, Arc<tokio::sync::Mutex<()>>>`, захват через `try_lock_owned`.
2. Между процессами: файл `data/<id>/.lock`, `fs2::FileExt::try_lock_exclusive`.
   Python-версия этот файл не видит, поэтому одновременный запуск Python и Rust не поддерживается (как сейчас с `--workers`).

Занято — ошибка `Busy`: HTTP 409 «Фото сейчас обрабатывается — подождите», код выхода CLI 3, ошибка MCP.

### Задачи

`JobRegistry` повторяет `jobs.py`: `Job { prompt, title, started, status: Running|Done|Error, log: Vec<String>, message }`,
одна задача на фото, лог доступен по ссылке `Arc<Mutex<Job>>`. Работа запускается в отдельном `std::thread` (Codex и модели блокирующие, tokio не нужен),
Новая версия всегда `v<N>.png`, родитель — выбранная версия.
Ошибка задачи не создаёт версию и удаляет недописанный `v<N>.png`.

Отчёты загрузки: `UploadReports` с TTL 30 мин и лимитом 100, вытеснение старых.

## 3. pc-imaging: ручные инструменты и цвет (R2.2, R2.7)

Тот же формат `ops` (JSON из браузера), тот же разбор и те же пределы `ADJ_RANGES`:
`parse_ops` → `Ops { rotate, flip_h, flip_v, crop: Option<Crop>, max_side, adj: BTreeMap<String, f32> }`.
`describe_ops` выдаёт тот же русский текст: он попадает в историю и в стили.

Порядок: отражение → поворот (холст растёт, `inscribed_rect` для горизонта) → кроп → размер → свет и цвет.

- Изображение внутри — `Rgb32FImage` / `Rgba32FImage` (0..1), альфа идёт отдельно, как в Python.
- `adjust_array`, `auto_adjust`, `smart_crop` (`_importance`, `_window_weight`) — построчный перенос формул numpy.
- Ресайз: `fast_image_resize` Lanczos3 — ближе всего к `Image.LANCZOS`.
- Поворот на произвольный угол: бикубический с расширением холста и заливкой, как `Image.rotate(..., BICUBIC, expand=True)`. Повороты на 90° идут без интерполяции (`image::imageops::rotate90`).
- Предпросмотр: копия до 1600 px в LRU-кеше, как сейчас.
- Экспорт: JPEG (`image::codecs::jpeg`, качество), WebP (`webp` crate, с потерями и качеством), PNG.

`color`: таблица 17³, чтение и запись `.cube`, трилинейный поиск в LUT, sRGB ↔ Lab (D65), `color_distance`, `harmonize`.

Паритет R2.7 проверяет тест: Python-скрипт `rust/tests/fixtures/make_golden.py` один раз готовит эталоны
для 12 наборов `ops`. Rust сравнивает среднюю разницу пикселей, порог 1/255. Эталоны лежат в git, Python в CI не нужен.

## 4. pc-masks: локальные модели (R2.3)

- Те же 4 модели и ссылки. Скачивание в `models/<file>.part`, затем `rename`. Прогресс идёт в лог задачи.
- Сессии `ort` создаются лениво, по одной на модель, в `OnceLock`. Прогрев — тот же `warm()` при открытии вкладки.
- `segment(key, size, mean, std)`: Lanczos до `size×size`, деление на max, нормализация, NCHW, min-max выхода, билинейно обратно.
- `detect_people`: препроцессинг YOLOX 640×640 с серыми полями 114, декодирование сетки strides 8/16/32, NMS, порог 0.35.
- `people_instances`, `label_components`, `_dilate`, `_protect`, `_crop_box` — перенос алгоритмов один в один.
- `lama_fill`: окно 512×512 на каждую область, маска 0/1, вклейка только под маской.
- `codex_fill`: фрагмент + копия с пурпурной маской → Codex → вклейка маски с мягким краем.
- `remove_background`: transparent | color | blur, как сейчас.

## 5. pc-codex: Codex CLI (R2, R3, R4)

Тексты промптов (`EDIT_TEMPLATE`, `STYLE_APPLY_TEMPLATE`, `JUDGE_TEMPLATE`, `COMPILE_TEMPLATE`) копируются без изменений в `prompts.rs`.

Запуск: `codex exec --json --skip-git-repo-check --ephemeral -s <sandbox> -C <dir> [-m model] - -i <images…>`.
Промпт идёт в stdin, `OPENAI_API_KEY` убирается из окружения, таймаут 15 мин.
JSONL читается построчно: `thread.started` → `thread_id`, `item.completed/agent_message` → ответ,
`describe_event` → строка лога. Если файла нет, берётся новейший из `~/.codex/generated_images/<thread_id>/`.

Отмена: `CancellationToken`. При отмене процесс Codex получает kill, задача уходит в Error «Отменено».
CLI так обрабатывает Ctrl+C (R3.4).

### Python для Codex

Codex пишет Pillow-код и `style.py`, поэтому ему нужен Python с Pillow и numpy. Поиск по порядку:

1. `PHOTO_CODEX_PYTHON`;
2. `<root>/.venv/bin/python` (Windows: `.venv\Scripts\python.exe`);
3. `python3` в `PATH`.

При старте выполняется `python -I -c "import PIL, numpy"`. Если не вышло:
- в лог и в `photo-codex doctor` идёт предупреждение;
- промпт правки говорит Codex использовать только генерацию картинок;
- компиляция стиля сразу выбирает режим `generative`, режим `script` недоступен.

`run_style_script` запускает `python -I style.py SRC OUT` с таймаутом 120 с, как сейчас.

## 6. pc-styles: стили и пакеты (R2.4)

Перенос `styles.py`: `compile_worker`, `edit_chain`, `style_settings` (по умолчанию harmonize true / 0.6, qa true / 7 / 2),
`_generative_with_qa` (попытки `v<N>_a<k>.png`, лучшая по оценке), `apply_item` (script | lut | generative), `start_batch`.

Пакеты в памяти. Параллельность Codex — `tokio::sync::Semaphore(2)` на процесс (`MAX_PARALLEL`).
Скрипт- и LUT-элементы ограничены числом ядер через `spawn_blocking`.

## 7. Веб (R2)

axum на `127.0.0.1:8765`. Привязка к другому адресу отклоняется с ошибкой.
Все маршруты и формы те же, что в `app.py`, `tools.py`, `masks.py`, `styles.py`. Обработчики тонкие и вызывают крейты.

Шаблоны `templates/` общие с Python, поэтому должны работать в Jinja2 и в minijinja.
Используется `minijinja-contrib` pycompat (`.items()`, `.rsplit()`) и фильтры `truncate`, `selectattr`, `map`, `round`.
Чего нет в minijinja, заменяется переменной, которую готовит обработчик. Такая правка тоже проверяется в Python-тестах.
Тест рендерит каждый шаблон на фикстурах и сравнивает HTML с Python-версией, игнорируя пробелы.

`css_v` считается из mtime `static/style.css`, как сейчас.

## 8. CLI (R3)

```
photo-codex [--root DIR] [--json] <команда>
  serve [--port 8765]
  mcp
  doctor                                 # codex, python+Pillow, модели, права на data/
  photos list | import <files…> | show <id> | delete <id>
  edit <id> "<запрос>" [--from N] [--model M]
  tools apply <id> --ops '<json>' [--from N]
  tools auto <id> [--from N]
  tools smartcrop <id> --aspect 4:5 [--from N]
  erase <id> --mask <png> [--engine lama|codex] [--hint TEXT] [--from N]
  background <id> --mode transparent|color|blur [--color '#fff'] [--blur 50] [--from N]
  export <id> [--version N] --format jpeg|webp|png [--quality Q] [--max-side PX] -o <file>
  styles list | show <sid> | create --from-photo <id> --name N | create --text FILE --name N
  styles compile <sid> | apply <sid> <id…> [--from-original]
```

- Долгие команды печатают лог задачи построчно в stderr. Итог идёт в stdout, с `--json` — одной JSON-строкой.
- Коды выхода: 0, 1 ошибка, 2 clap, 3 `Busy`, 130 Ctrl+C.
- `tools smartcrop` и `tools auto` сразу применяют результат и создают версию.

## 9. MCP (R4)

`rmcp`, stdio. Каждый инструмент — тонкая обёртка над теми же функциями, что CLI.

| Инструмент | Вход | Выход |
|---|---|---|
| `list_photos` | — | id, имя, число версий, текущая |
| `show_photo` | id | дерево версий с промптами |
| `import_photo` | path | id или ошибка |
| `edit_photo` | id, prompt, from? | `job_id` |
| `apply_tools` | id, ops, from? | новая версия |
| `auto_adjust` | id, from? | новая версия и подобранные значения |
| `smart_crop` | id, aspect, from? | новая версия |
| `erase` | id, mask_path, engine, hint?, from? | `job_id` |
| `remove_background` | id, mode, color?, blur?, from? | `job_id` |
| `export_photo` | id, version?, format, quality?, max_side?, out_path | путь |
| `list_styles` | — | id, имя, режим, статус |
| `apply_style` | style_id, ids, from_original? | `job_id` пакета |
| `job_status` | job_id | status, последние 50 строк лога, итог |

- `job_id` — `photo:<id>` или `batch:<bid>`. Задачи живут, пока жив процесс MCP.
- Пути `import_photo` и `export_photo` — абсолютные. Экспорт не перезаписывает файл без `overwrite: true`.
- Любая ошибка — `CallToolResult` с `is_error: true` и текстом. Паники ловятся `catch_unwind`.
- Удаления нет (R4.5).

Регистрация в Claude Code: `claude mcp add photo-codex -- photo-codex --root /path mcp`.

## 10. Ошибки и логи

- Крейты возвращают `thiserror`-ошибки: `NotFound`, `Busy`, `BadInput(String)`, `History(String)`, `Codex(String)`, `Io`.
- Веб: NotFound → 404, Busy → 409, BadInput → 400, остальное → 500 с текстом, как `HTTPException`.
- Логи процесса — `tracing` в stderr. Логи задачи видит пользователь, их тексты на русском, как сейчас.

## 11. Тесты (R5)

- Все тесты стартуют через `test_root()`: без `KIROCREW_SCRATCH` — паника с понятным текстом, иначе временный каталог внутри него.
- Codex заменяется трейтом `CodexRunner`. В тестах — `FakeCodex`, который пишет заданную картинку и JSONL. Модели заменяются трейтом `Segmenter` с фейками.
- Сеть запрещена: скачивание моделей в тестах возвращает ошибку.
- Переносятся сценарии `tests/test_history.py`, `test_jobs.py`, `test_uploads.py`, `test_compatibility.py`.
- Совместимость: фикстуры `meta.json` и стилей из Python читаются, изменяются, сохраняются; Python-тест `tests/test_rust_compat.py`
  читает каталог, записанный Rust. Он запускается, только если есть собранный `rust/target/debug/photo-codex`.
- Отдельно: эталоны пикселей (§3), рендер шаблонов (§7), коды выхода CLI, вызов каждого MCP-инструмента через in-process клиент `rmcp`.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

## 12. Порядок переноса

1. pc-core + CLI `photos` — сразу видно совместимость данных.
2. pc-imaging + `tools`/`export`.
3. pc-codex + `edit`.
4. Веб: галерея, фото, загрузка, инструменты, статус.
5. pc-masks + вкладка «Стереть и фон».
6. pc-styles + стили и пакеты.
7. MCP.
8. Паритет-тесты, README.

## Риски

- Пиксели Pillow и `image` расходятся в ресайзе и повороте. Порог 1/255 может не пройти на краях; тогда сравнение идёт без рамки 2 px.
- minijinja не равен Jinja2 на 100 %. Шаблоны могут потребовать мелких правок, которые проверяются в обеих версиях.
- `ort` скачивает onnxruntime при сборке (~30 МБ). Офлайн-сборка требует `ORT_LIB_LOCATION`.
