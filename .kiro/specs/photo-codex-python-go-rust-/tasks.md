# Задачи: Photo Codex на Rust с CLI и MCP

Основано на утверждённых `requirements.md` и `design.md`. Задачи выполняются по порядку.
После каждой задачи из `rust/` запускаются `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`
и `cargo test`. Тесты требуют `KIROCREW_SCRATCH`. Python-код не меняется, кроме задач 15 и 24.
Работа идёт в ветке `feat/rust-port`, слияние делает пользователь.

## Этап 1. Основа и данные

- [x] 1. Создать Cargo workspace `rust/` с крейтами `pc-core`, `pc-imaging`, `pc-masks`, `pc-codex`, `pc-styles`, `photo-codex`.
  - Общие версии зависимостей в `[workspace.dependencies]`, edition 2021, `rust-toolchain.toml` со stable.
  - `photo-codex --help` показывает подкоманды `serve`, `mcp`, `doctor`, `photos`, `edit`, `tools`, `erase`, `background`, `export`, `styles`.
  - Добавить `rust/target/` в `.gitignore`.
  - Проверка: `cargo build`, `photo-codex --help`.
  - _R3.1, design §1_

- [x] 2. Тестовая обвязка в `pc-core`: `test_root()` создаёт временный каталог внутри `KIROCREW_SCRATCH` и падает с понятным текстом без него. Сеть в тестах запрещена.
  - Проверка: тест без переменной падает с ожидаемым сообщением; тест с ней создаёт `data/` и `styles/` внутри scratch.
  - _R5.2, design §11_

- [x] 3. Модели данных `PhotoMeta`, `Version`, `StyleMeta` с `#[serde(flatten)] extra`. Чтение и атомарная запись JSON (отступ 2, UTF-8 без экранирования, `.tmp` + `rename`).
  - Фикстуры: скопировать в `rust/tests/fixtures/` три `meta.json` и один `style.meta.json`, созданные Python-версией (ветки, ручная правка с `ops`, стиль с `attempts`).
  - Проверка: чтение → запись → чтение сохраняет все поля, включая незнакомые.
  - _R1.1, R1.2, design §2_

- [x] 4. Функции хранилища: `Root` (`--root`, `PHOTO_CODEX_ROOT`, текущий каталог), проверка ID, `photo_dir`, `list_photos`, `current_version`, `next_version_n`, `version_chain`, `add_version`, `list_styles`, чтение `presets.yaml`.
  - Проверка: перенесены сценарии `tests/test_history.py` — ветки v1 → v3 и v2, цикл, нет родителя, дубль номера.
  - _R1.3, R1.4, design §2_

- [x] 5. `import_upload`: EXIF-поворот, приведение к RGB/RGBA, `v0.jpg` (quality 95) для RGB JPEG, иначе `v0.png`, лимит 89 478 485 пикселей (`MAX_IMAGE_PIXELS` Pillow: Python превращает предупреждение в отказ), удаление каталога при ошибке. `UploadReports` с TTL 30 мин и лимитом 100.
  - Проверка: перенесены сценарии `tests/test_uploads.py`: битый файл, смесь верных и неверных, EXIF-ориентация 6, отчёт истекает и вытесняется.
  - _R2.1, design §2_

- [x] 6. Блокировки и задачи: `PhotoLocks` (память + `data/<id>/.lock` через `fs2`), ошибка `Busy`, `JobRegistry` с одной задачей на фото, удаление недописанного `v<N>.png` при ошибке.
  - Проверка: перенесены сценарии `tests/test_jobs.py`; второй процесс (`std::process::Command` на тестовый бинарник) получает `Busy`.
  - _R2.6, design §2_

- [x] 7. CLI `photos list | import | show | delete`, флаги `--root`, `--json`, коды выхода 0/1/2/3, команда `doctor` (codex в PATH, Python с Pillow/numpy, модели, запись в `data/`).
  - Проверка: интеграционный тест через `assert_cmd` на копии фикстур; `delete` занятого фото даёт код 3.
  - _R3.1–R3.3, design §8_

## Этап 2. Ручные инструменты и экспорт

- [x] 8. Эталоны пикселей: `rust/tests/fixtures/make_golden.py` готовит из 3 фото (пейзаж, портрет, PNG с альфой) результаты для 12 наборов `ops`, `auto_adjust`, `smart_crop` 4:5 и LUT. Эталоны и JSON с ожидаемыми значениями лежат в git.
  - Проверка: скрипт запускается `.venv/bin/python -I rust/tests/fixtures/make_golden.py` и повторно даёт те же файлы.
  - _R2.7, design §3_

- [x] 9. `pc-imaging::ops`: `parse_ops` с пределами `ADJ_RANGES`, `ops_is_noop`, `describe_ops` (тот же русский текст), `geometry` (отражение, поворот BICUBIC с расширением, `inscribed_rect`, кроп с `aspect`, ресайз Lanczos3).
  - Проверка: юнит-тесты разбора и текста; геометрия совпадает с эталонами по размеру ровно, по пикселям — средняя разница ≤ 1/255.
  - _R2.2, R2.7_

- [x] 10. `pc-imaging::adjust`: `adjust_array` для 8 ползунков, `auto_adjust`, `smart_crop` (`_importance`, `_window_weight`), превью до 1600 px с LRU-кешем.
  - Проверка: эталоны пикселей; значения `auto_adjust` отличаются от Python не больше чем на 0.01; окно `smart_crop` — не больше чем на 1 % стороны.
  - _R2.2, R2.7_

- [x] 11. `pc-imaging::color`: таблица 17³, чтение и запись `.cube`, трилинейный LUT, sRGB ↔ Lab, `color_distance`, `harmonize`. `pc-imaging::export`: JPEG/WebP/PNG с качеством и `max_side`.
  - Проверка: `.cube` от Python читается и записывается без изменений; LUT и гармонизация сходятся с эталонами; экспорт открывается и имеет нужный размер.
  - _R2.2, R2.4, R2.7_

- [x] 12. CLI `tools apply | auto | smartcrop` и `export`. Ручная правка создаёт версию с текстом `describe_ops` и полем `ops`, Codex не запускается.
  - Проверка: интеграционный тест: новая версия, верный родитель при `--from`, Python-версия читает результат (по фикстуре).
  - _R1.4, R3.1_

## Этап 3. Codex

- [x] 13. `pc-codex`: трейт `CodexRunner`, реальный запуск `codex exec --json …` через `tokio::process`, промпты из `codex_runner.py` без изменений в `prompts.rs`, разбор JSONL и `describe_event`, запасной файл из `~/.codex/generated_images/`, таймаут 15 мин, отмена через `CancellationToken`, удаление `OPENAI_API_KEY`.
  - Поиск Python: `PHOTO_CODEX_PYTHON`, `.venv`, `python3`, проверка `import PIL, numpy`; без них промпт запрещает Pillow. `run_style_script` с таймаутом 120 с.
  - Проверка: `FakeCodex` — скрипт-заглушка, который печатает записанный JSONL и пишет картинку; тесты на лог, запасной файл, код ошибки, отмену, отсутствие `codex` в PATH.
  - _R2.1, R3.4, design §5_

- [x] 14. CLI `edit <id> "<запрос>" [--from N] [--model M]`: история только своей ветки (последние 8), лог в stderr, итог в stdout. Ctrl+C убивает Codex, код 130, версия не создаётся.
  - Проверка: тест с `FakeCodex`; тест прерывания отправляет SIGINT процессу CLI.
  - _R1.4, R3.1, R3.4_

## Этап 4. Веб

- [x] 15. Совместимость шаблонов: подключить minijinja с `pycompat`, `truncate`, `css_v`. Каждый шаблон рендерится на фикстурах. Что minijinja не умеет, заменить переменной из обработчика в обеих версиях. Python-тесты остаются зелёными.
  - Проверка: тест сравнивает HTML Rust и снимки из Python (`rust/tests/fixtures/html/`), игнорируя пробелы; `.venv/bin/python -m unittest discover -s tests`.
  - _R2.5, design §7_

- [x] 16. axum: `serve` только на `127.0.0.1` (порт 8765), `static/`, галерея, загрузка с отчётом, страница фото, `/p/{pid}/edit`, `/p/{pid}/status`, смена текущей версии, удаление, `/img/{pid}/{name}`, favicon. Ошибки: 404, 409, 400, 500.
  - Проверка: тесты через `tower::ServiceExt::oneshot`; 409 при занятом фото; попытка `--host 0.0.0.0` отклоняется.
  - _R2.1, R2.6_

- [x] 17. Маршруты вкладки «Инструменты»: превью, авто, умный кроп, применить, экспорт.
  - Проверка: тесты маршрутов; ручная проверка в браузере на копии `data/`: каждый ползунок, кроп, экспорт.
  - _R2.2_

## Этап 5. Маски и модели

- [x] 18. `pc-masks`: трейт `Segmenter`, скачивание моделей в `models/*.part` + `rename`, ленивые сессии `ort`, прогрев, `segment`, `detect_people` (YOLOX, NMS, порог 0.35), `people_instances`, `label_components`, `dilate`, `protect`, `crop_box`.
  - Проверка: юнит-тесты постобработки на синтетических тензорах; тест сети запрещён и даёт понятную ошибку; `#[ignore]` тест на реальных моделях для ручного запуска.
  - _R2.3, design §4_

- [x] 19. `lama_fill`, `codex_fill`, `remove_background` (transparent, color, blur). Маршруты вкладки «Стереть и фон». CLI `erase` и `background`.
  - Проверка: с фейковым `Segmenter` пиксели вне маски не меняются; ручной `#[ignore]` прогон LaMa на одном фото; страница работает в браузере.
  - _R2.3, R3.1_

## Этап 6. Стили и пакеты

- [x] 20. `pc-styles`: создание из фото (`edit_chain`, эталон до/после) и из текста, `compile_worker` (script → проверка → LUT, иначе generative), смена режима, настройки по умолчанию (harmonize true/0.6, qa true/7/2).
  - Проверка: тесты с `FakeCodex` на каждый исход компиляции; без Pillow сразу generative.
  - _R2.4_

- [x] 21. Пакеты: `apply_item` для script, lut и generative; QA с попытками `v<N>_a<k>.png` и выбором лучшей; гармонизация; `Semaphore(2)` для Codex; «от оригинала».
  - Проверка: тест, что одновременно идёт не больше 2 Codex; тест выбора лучшей попытки; Python читает версии с `attempts`.
  - _R2.4, R1.2_

- [x] 22. Веб-страницы стилей и пакетов (все маршруты `styles.py`) и CLI `styles list | show | create | compile | apply`.
  - Проверка: тесты маршрутов и CLI; ручной прогон в браузере: стиль из фото, пакет из 3 фото.
  - _R2.4, R3.1_

## Этап 7. MCP

- [x] 23. `photo-codex mcp` на `rmcp` (stdio): 13 инструментов из design §9, `job_id` для долгих задач, `job_status` с последними 50 строками, абсолютные пути, экспорт без перезаписи без `overwrite`, ошибки как `is_error`, `catch_unwind`. Удаления нет.
  - Проверка: in-process клиент `rmcp` вызывает каждый инструмент с `FakeCodex`; список инструментов не содержит удаления; ручная регистрация `claude mcp add photo-codex -- <path>/photo-codex --root <root> mcp` и одна правка из Claude Code.
  - _R4.1–R4.5_
  - Итог: rmcp-клиент вызвал все 13 инструментов; 100 Rust-тестов, fmt и clippy прошли. Claude Code подключён через `claude mcp add --scope project` в scratch: `edit_photo` → `job_status` → v2. Только тестовый Codex, личные данные не менялись.

## Этап 8. Паритет и документация

- [x] 24. Тест обратной совместимости `tests/test_rust_compat.py`: Python открывает каталог, созданный Rust (импорт, ручная правка, правка с `FakeCodex`, стиль). Пропускается, если нет `rust/target/debug/photo-codex`.
  - Проверка: `cargo build` и `.venv/bin/python -m unittest discover -s tests -v`.
  - _R1.2, R5.3_
  - Итог: 30 Python-тестов прошли. Новый тест проверяет обе ветки, PNG, QA attempts, стиль, незнакомые поля и повторное чтение Rust после записи Python.

- [x] 25. Финальная проверка паритета: пройти R2.1–R2.7 по списку в браузере на копии реальной `data/`, записать итог в этот файл. Добавить раздел «Rust-версия» в `README.md`: сборка, `serve`, CLI, MCP, `PHOTO_CODEX_PYTHON`, `doctor`.
  - Проверка: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, Python-тесты, `git diff --check`.
  - _R1–R5_
  - Итог: Playwright (Chrome) на release-сборке и копии `data/`, Codex — заглушка, модели настоящие; 22 из 22 проверок, ошибок JavaScript нет.
    - R2.1: галерея, загрузка с отчётом (битый файл отклонён), правка через Codex, история, смена текущей версии, экспорт, удаление — да.
    - R2.2: поворот, отражение, горизонт, 4:5, умный кроп, «Авто», экспозиция, размер 900 px → новая версия; экспорт JPEG/WebP/PNG не меняет дерево — да.
    - R2.3: поиск людей (YOLOX + U²-Net), кисть + LaMa, размытие фона (IS-Net); модели скачаны в `models/` — да.
    - R2.4: стиль из фото, страница стилей, пакет из 2 фото с генеративным стилем — да.
    - R2.5: общие `templates/` и `static/`, 21 HTML-эталон совпадает (задача 15) — да.
    - R2.6: удаление и смена версии во время правки → HTTP 409 «Фото сейчас обрабатывается» — да.
    - R2.7: golden-тесты пикселей против Pillow, не больше 1/255 — да.
    - Проверки: `cargo fmt --check`, clippy, `cargo test`, 30 Python-тестов, `git diff --check` — прошли.
