# VoicePaste — актуальний план

## Пріоритети

- **Live paste delivery (reopened):** користувач повторно повідомив про втрату
  чанків після foreground/retry-захисту. Успішний SendInput не підтверджує прийняття
  тексту редактором; причина конкретного випадку не встановлена. Режим Chunked
  накопичує всі фіналізовані блоки без clipboard-змін до Stop і робить одну вставку.
  Реальна надійність Live та native paste acceptance залишаються відкритими.
- **Gaming / GPU pressure (2026-12-06):** під запущеною Kingdom Come Deliverance II
  на RTX 4070 Ti (12 GB) large-v3 / CUDA не завершив Initialize за 45 с;
  CPU завантажився за 7,3 с і обробив 10 с аудіо за 13–14 с. На тому самому
  аудіо large-v3-turbo / CUDA: load 1,7 с, decode 0,6–1,2 с; Debug host file mode
  завершився за 6 с. На початку зайнято 10,9 GB VRAM; це свідчить про тиск
  GPU-пам'яті, але без native stack/allocator trace конкретне місце очікування
  не встановлено. Після CPU fallback усунуто повторну ініціалізацію CUDA для
  наступного чанка. Для CUDA Auto додано попередню перевірку вільної VRAM:
  за недостатньої пам'яті модель одразу стартує на CPU з одноразовим повідомленням.
  Запит NVML на цій машині зайняв 36 мс; оцінка не резервує VRAM, тому native
  stall за зміни навантаження/відсутності telemetry та реальний microphone/paste/
  toast acceptance під грою залишаються відкритими. Orca cache містив large-v3-turbo Q8 GGUF,
  VoicePaste Release settings — large-v3 / CUDA Auto; це різні ваги/backend.
- **Performance:** користувач повідомив про дуже повільне розпізнавання довгих
  записів. Потрібні порівняльні вимірювання Whisper/Parakeet на тому самому аудіо;
  додавання моделі саме по собі не закриває цей дефект.
- **Chunk punctuation:** користувач повідомив про крапки між частинами одного
  речення після пауз. Перенесено offline preview/finalization Orca: проміжні
  фрази не вставляються, фінальний span декодується разом. Пунктуація залишається
  рішенням моделі; якість на реальних UK диктуваннях потребує device acceptance.
- **TinyASR на macOS (відкладено):** код є в гілці `feature/macos-tinyasr` (PR #2), під macOS ще не
  збирався. Лишилося вибрати джерело файлів (Hugging Face чи release `models`) і перевірити на Mac.
- **CI:** підтвердити Windows і macOS product jobs реальним запуском GitHub Actions.
- **Перед релізом:** перевірити portable package на чистій Windows, ліцензії та
  спосіб підтвердження автентичності релізу. Публікація потребує окремого дозволу.

## Parakeet і поступова вставка тексту

- [x] Windows: Parakeet TDT v3 CPU INT8 / CUDA FP32 у чинному worker, GPU-first Auto;
  CUDA-only fail-closed, actual neural execution перевіряється startup-профілем;
  pinned ONNX artifacts і portable CUDA/cuDNN/NVRTC runtime без системного SDK,
  спільне provisioning/verification/IPC, окрема статистика frontend/inference.
  Довгі файли обмежені chunks до 30 с. Реальна українська якість ще не перевірена.
  На RTX 4070 Ti синтетичний EN запис 66.28 с: близько 0.35 с GPU inference проти
  2.6 с CPU inference у Debug; це не вимір повної paste latency або якості UK.
- [ ] Apple Silicon: під'єднати той самий TDT adapter через композицію worker,
  додати target-scoped ONNX Runtime packaging і каталог, перевірити CPU/native
  acceleration без прихованого fallback. Не дублювати application/model lifecycle.
- [x] Керований у Settings режим live phrase insertion реалізовано спільно для моделей і ОС;
  device acceptance залишається окремою задачею нижче.
  Orca reference reviewed 2026-12-01:
  [catalog](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech/model-catalog.ts),
  [pause segmenter](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech/stt-vad-pause-segmenter.ts),
  [chunk bound](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech/stt-offline-audio-chunker.ts).
  Parakeet v3 позначена recommended, streaming=false. Silero thresholds 0.5/0.35,
  pause 600 мс, preroll 400 мс, minimum speech 250 мс; до 30 с, пошук тихої точки
  в останніх 5 с вікнами 100 мс. Це VAD segmentation + offline decode.
- [x] Audio callback лише публікує bounded PCM; спільний PCM writer використовує
  bounded RMS/dBFS сегментацію (не Silero streaming) і публікує завершені фрази.
  Пауза 200–2000 мс (600), поріг -70..-15 dBFS (-40). Recording триває,
  поки worker обробляє попередню фразу; Stop flush-ить останню фразу і чекає drain.
  Запис залишається recovery source, черга на диску/у пам'яті має явний ліміт і
  видиму помилку при переповненні, без мовчазної втрати або unlimited buffering.
- [x] Спільний application coordinator: session + ChunkId + request/generation,
  одна впорядкована черга inference/paste, відкидання stale/duplicate results,
  Unicode spacing між фразами, окремий стан recording-with-pending-work.
  Native adapters тільки виконують focus/clipboard/paste effects.
- [x] Звірено scheduling з Orca на тому самому pinned commit:
  [worker queue](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech/stt-worker.ts)
  серіалізує init/feed/stop через один Promise chain; окремого worker на фразу немає.
  Один recognizer/session використовується повторно. Stop чекає останніх audio frames;
  cancel позначає stream одразу, щоб queued feed не виконував inference.
  VoicePaste вже має FIFO та один in-flight chunk, паралельний capture і drain після Stop;
  bounded overflow зберігає оригінальний запис, а не створює додаткові ML workers.
- [x] Adaptive backlog control за прикладом Orca, погоджений запитом скопіювати
  алгоритм фіналізації повністю (після попереднього відкладення оптимізацій):
  [recognizer](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech/stt-transcribe-cpp-recognizer.ts)
  після двох поспіль phrase decodes довших за покриту ними мову/паузи вимикає
  pause cuts до кінця dictation, зберігаючи 30-секундну межу й Stop flush.
  Політика session-local і перевіряє session/chunk identity та дві послідовні
  preview-метрики; fast decode скидає лічильник, finals/duplicates не впливають.
  При перевантаженні понад bounded capacity оригінал залишається recovery source.
  Наведений нижче benchmark зберігає застереження: швидший inference не гарантовано.
- [x] Перенесено повторний decode обмеженого span для контексту/пунктуації:
  Orca показує partial текст фраз, а при commit (від 20 с / перед перевищенням
  30 с / Stop) може повторно розпізнати span разом. Це додатковий inference;
  у перевіреному desktop controller `onLiveText` оновлює тільки preview/pill,
  а вставку викликає `onFinal`: уже вставлені finals не переписуються. Це треба
  повторено у VoicePaste замість негайного paste кожного чанка. Джерела:
  [controller](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/renderer/src/components/dictation/DictationController.tsx),
  [indicator](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/renderer/src/components/dictation/DictationIndicator.tsx).
  Поведінку встановленої версії Orca з цим commit не звірено; спостереження
  користувача про вставку на кожній короткій паузі не вважати поясненим цим review.
  VoicePaste також не переписує вставлений текст: preview обмежений 240 Unicode
  символами в наявному shared GPUI overlay, final вставляється один раз.
  Core Span тримає до 30 с PCM, commit від 20 с elapsed coverage/перед переповненням/
  Stop; одна готова preview-фраза reuse-иться без inference. Open tail на Stop
  не проходить зайвий preview decode. Матеріалізація WAV/черга/worker залишаються
  в чинних адаптерах; IPC v3 не змінено. Native ML не завантажується в host.
  Межа переносу: чинний налаштовуваний RMS/dBFS детектор пауз збережено,
  Silero probability API в host та нові streaming-моделі не додавалися. Існуючий
  optional worker Silero VAD не змінено. AI cleanup через агента не додається.
  У перевіреному Orca prompt задає словник лише моделям із `context_prompt`;
  загального system prompt для безшовного STT не знайдено. Окремий опційний
  [AI cleanup](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/shared/speech/dictation/dictation-cleanup.ts)
  редагує пунктуацію/регістр/числа через обраного агента за увімкненим consent.
  [Delivery](https://github.com/stablyai/orca/blob/9d61410617216f202b6af272abc04a3c0f72bb12/src/renderer/src/components/dictation/dictation-transcript-delivery.ts)
  може утримувати finals до завершення cleanup. Наявність цієї можливості в коді
  не доводить, що її ввімкнув користувач; не додавати зовнішню відправку тексту
  або переписування вже вставленого тексту в межах дослідження.
- [x] Режим увімкнений за замовчуванням; збережений явний вибір зберігається.
  Галочка керує доступністю налаштувань паузи та порога тиші.
  Escape під час recording/draining скасовує хвіст і
  майбутні вставки; вже вставлений текст не видаляємо й не обіцяємо rollback.
  Кожен final використовує спільний paste path із відновленням початкового focus;
  перемикання вікна не зупиняє запис/чергу. Paste failure зберігає recovery audio.
  Поточний режим once-after-Stop зберігає контракт Escape без clipboard effects.
- [x] Детерміновані тести: поріг/короткі паузи, безперервна мова, Stop під час decode, cancel,
  queue pressure, restart worker, stale/out-of-order completion, focus change,
  paste failure і joining. Native CPU/CUDA перевірка з реальним PCM writer та
  packaged worker підтвердила, що preview не вставляється, дві фрази фіналізуються
  разом до Stop, tail після Stop вставляється один раз; без clipboard/mic effects.
- [ ] Device acceptance: мікрофон, шум і тиха мова, реальні paste/focus/Escape,
  Settings на 175% і Apple Silicon. Виміряти latency після паузи, total time, peak RAM
  на однакових довгих EN/UK записах; device/paste/visual acceptance окремо.

## Перевірка укрупнення чанків — 2026-12-01

Native packaged Debug worker на RTX 4070 Ti; синтетичний англійський запис:
три однакові фрази з 600 мс тиші після кожної, разом 26.655 с. Порівняно три
окремі послідовні запити з одним запитом на той самий конкатенований PCM.
Одна завантажена модель, English, beam 1, worker VAD off; час wall включає
WAV/preparation/inference/IPC, не model loading, microphone/capture чи paste.
Формати прогріто, порядок separate/merged чергувався; нижче медіани трьох
виміряних прогонів після warm-up (мс):

| Model / device | Three requests | One merged request |
| --- | ---: | ---: |
| Whisper large-v2 / CUDA | 1548.13 | 7266.48 |
| Parakeet TDT v3 / CUDA | 206.67 | 175.61 |
| Parakeet TDT v3 / CPU | 1113.02 | 1133.30 |

Окремий exploratory CPU large-v3-turbo прогін: warm-up 30120.75 / 29933.58 мс,
після нього 29714.82 / 20034.31 мс (лише одна виміряна пара, без висновку про
стабільний відсоток виграшу). В усіх результатах знайдено три контрольні фрази;
це не WER/оцінка української якості. Методика й raw результати в ignored
`build/cache/research/chunk-benchmark.ps1`, `chunk-benchmark.json` та
`chunk-benchmark-cpu-whisper.json`; вони не є продуктом чи персональним аудіо.

На момент benchmark було вирішено залишити pause cuts і FIFO та відкласти
автоматичне укрупнення. Пізніший запит скопіювати алгоритм Orca погодив
preview/span/final та two-slow policy, описані вище. Невеликий абсолютний виграш Parakeet
CUDA не компенсує пізнішу першу вставку; Whisper CUDA на цьому записі став
приблизно у 4.69 раза повільнішим. CPU Turbo потребує повторних вимірювань перед
окремою обґрунтованою політикою. Результат не переносити на інші backends,
beam/VAD settings, мови чи реальні диктування без перевірки.

## Обмеження

- Не змінювати погоджений focus/paste fallback. Автоматичне завантаження моделі та
  ручний retry працюють без confirmation; повідомлення про помилки зберігаються.
- Не зупиняти застосунок чи запис і не втрачати Settings drafts, prompts або дані.
- Не завантажувати моделі, не встановлювати SDK і не публікувати реліз без дозволу.
