<p align="center">
  <img src="assets/organazio-readme.png" width="320" alt="Organazio: a little dragon climbing out of a window grid">
</p>

<h1 align="center">Organazio</h1>
<p align="center">A small native Windows tiling manager. Real Windows desktops. No webview.</p>

**Локальная версия 1.3.3; опубликованный релиз — 1.3.2.** Программа написана на Rust с Win32, DWM и документированным `IVirtualDesktopManager`. Один процесс, без GUI-фреймворка, сторонних Rust-зависимостей, собственного композитора или замены рабочих столов. Номер версии не гарантирует стабильность; ограничения совместимости приведены ниже.

Organazio arranges eligible windows into an initially even grid on each monitor of the current native Windows virtual desktop. Version 1.3 adds manual resize proportions. It provides GlazeWM-style directional controls without hiding windows to imitate workspaces.

## Download and run

Download the Windows x64 ZIP from [Releases](https://github.com/dotliberty/Organazio/releases), extract it, and run `organazio.exe`. Windows 11 x64 is the intended platform.

**It starts moving eligible windows immediately. Save your work first. Do not run it alongside GlazeWM, Komorebi, or another tiling manager.** Administrator privileges are not required; elevated application windows may reject operations.

The executable is unsigned. Windows may show a SmartScreen warning. Do not disable system protections; inspect the source or build it yourself if you do not trust a download.

**Pause: Alt+Shift+P. Exit: Alt+Shift+E.** A console window is currently expected; removing it while preserving diagnostics is on the roadmap.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| Alt+H | Toggle the native menu under the cursor |
| Alt+arrow keys | Focus left / down / up / right |
| Alt+J/K/L | Focus down / up / right |
| Alt+Shift+H/J/K/L or Alt+Shift+arrow keys | Swap windows in that direction |
| Alt+Shift+Space | Toggle floating / tiled |
| Alt+T | Return a floating window to the grid |
| Alt+F | Toggle native maximization |
| Alt+M | Minimize the focused window |
| Alt+Shift+P | Pause / resume management |
| Alt+Shift+Q | Ask the focused application to close its window |
| Alt+Shift+E | Exit Organazio |
| Win+Ctrl+Left/Right | Switch native Windows desktops |
| Win+Tab | Manage native desktops and move windows |

Bindings are based on the [GlazeWM sample configuration](https://github.com/glzr-io/glazewm/blob/main/resources/assets/sample-config.yaml), but Organazio is not a compatible reimplementation. Alt+F uses native maximization, not fullscreen. Shortcuts are defined in the single `BINDINGS` table in `src/shortcuts.rs`. A registration conflict aborts startup and releases acquired resources.

Alt+H открывает нативную композицию с центром у курсора; у края монитора она сдвигается внутрь рабочей области. В 1.3.3 оформление следует предоставленным образцам: собственный блочный wordmark **organazio** с контуром букв и отдельные скруглённые кнопки с монохромными значками. Общего прямоугольного фона у Home нет: между объектами виден настоящий рабочий стол, прозрачные промежутки пропускают мышь. У каждой кнопки своя плашка и обводка; её внутренняя область целиком кликабельна. Segoe UI используется для подписей, Consolas — для сочетаний. Композиция 640×400 логических пикселей и сплошная панель справки 1100×720 вписываются в рабочую область. Нет затемнения экрана, фоновой имитации приложений, размытия или анимации. Иллюстрация README и иконка EXE не меняются.

Главное меню содержит **Клавиши** и **Паузу / Продолжить** рядом; отдельная кнопка **Выход** той же ширины расположена по центру ниже. **Крестиков нет.** Нижняя кнопка **Esc — Закрыть** скрывает только интерфейс, не Organazio. Для завершения программы служит «Выход» или Alt+Shift+E. Справка открывается по центру текущего монитора меню и сохраняет непрозрачный фон с четырьмя разделами. Стрелка Back, клавиша Esc и кликабельная **Esc — Назад** возвращают в меню у текущего курсора. Esc из меню, повторное Alt+H или активация другого приложения скрывают интерфейс. Tab, Shift+Tab, Enter и Space обслуживаются нативными кнопками.

Clicking Pause / Resume dismisses the menu immediately before running the action, even if the pointer stays on the button. There is no timer, hover condition, or intentional delay. Keys and Back navigate without dismissing the panel; Exit dismisses it and shuts down. Using the global pause hotkey does not automatically dismiss an open panel.

Drag either view with the left mouse button on its background, wordmark, or small footer hint. Buttons and the entire shortcut table retain their normal input behavior and never start a drag. Dragging uses capture only while the button is held; release, Escape, cancellation, or losing capture ends it. Escape during a drag cancels movement rather than navigating. Both Back and Escape from the shortcut page open the menu at the **current cursor**, just like a fresh Alt+H invocation; no old menu position is restored.

Обе страницы используют одно переиспользуемое Win32 tool-окно поверх обычных и плавающих окон. Справка остаётся доступной на паузе; все сочетания берутся из того же реестра, что регистрация горячих клавиш. Полный текст четырёх разделов хранится в доступной нативной подписи справки; прежнего ListView, выбора строк и прокрутки больше нет. Язык следует языку Windows: русский или английский с английским fallback. Нет webview, дополнительного таймера, потока или процесса.

### Automatic appearance

The panel follows the Windows **app** color mode (Settings → Personalization → Colors → Choose your mode), independently of the shell/taskbar mode. It checks the current user's `AppsUseLightTheme` preference when opened and responds to Windows setting, theme, and system-color notifications while alive. No theme polling, additional thread, or change to Windows settings is needed.

Both modes cover the panel background, text, tiles, and shortcut table. High Contrast takes priority and uses Windows system colors. A missing, invalid, or unreadable preference also falls back to system colors. Native selection indicators and scrollbars remain Windows-owned. No undocumented dark-mode ordinals or private theme-class names are used.

## Behavior

- Each monitor uses its own work area, excluding the taskbar. An incomplete final row fills the available width.
- Window order is kept in memory per desktop GUID and monitor, not by desktop number.
- Minimized, maximized, cloaked, owned, tool, no-activate, and non-resizable windows are excluded from automatic tiling.
- Automatic layout does not activate windows or change Z-order. DWM frame bounds account for invisible resize borders.
- Two matching snapshots precede layout. Desktop membership is checked again before each move. COM errors or ambiguous desktop identity suspend movement rather than guessing.
- A 250 ms message-loop timer detects desktop and work-area changes. At idle, it checks desktop identity and monitor work areas without enumerating all windows. There is no busy-loop or async runtime.
- Floating state follows HWND+PID while the process runs. Destroy events remove stale entries before handle reuse. Closing or minimizing a window removes it from the active grid.
- Dragging temporarily suspends layout. Pause leaves windows visible. Exit leaves all windows at their last positions.
- A named mutex prevents a second Organazio instance. Do not run the old GridWM prototype alongside it.

## Native desktop limitations

**Stable virtual-desktop switching is the goal, not yet a verified guarantee.** The documented Windows API provides no atomic "check desktop and move window" transaction. Snapshot stabilization and repeated checks reduce races but do not prove their absence during rapid switching.

Current desktop identity is derived from the foreground window. System UI, transition animations, and windows pinned across all desktops may postpone layout. Windows whose own GUID differs from the inferred current desktop are excluded. There is no reliable documented API here for detecting pinned state.

Pinned windows, Explorer restarts, mixed-DPI monitors, monitor disconnection, application minimum sizes, and elevated windows still need systematic manual testing. A successful process launch is not a completed compatibility test. CPU and memory consumption have not been benchmarked.

There is no persisted layout, configurable application exclusion list, keyboard resize mode, keyboard monitor transfer, IPC, configuration UI, custom desktop shortcuts, or full GlazeWM command compatibility. Resizable unowned dialogs may enter the grid. A broken COM connection may require restarting Organazio.

### Manual resize adaptation (1.3)

Меняй размер плиточного окна за обычную границу или угол: соседи подстраиваются во время жеста с интервалом примерно 33 мс, без перемещения окна под мышью самим Organazio. После отпускания итоговые пропорции сохраняются и применяется стабилизированная раскладка. Горизонтальный resize сдвигает внутреннюю границу между соседними ячейками ряда; вертикальный — между целыми рядами; угол может менять обе. Обычное перемещение не меняет пропорции, внешняя граница не расширяет рабочую область. При достижении защитного минимума соседа предпросмотр ограничивается, а окончательный размер активного окна корректируется после отпускания.

Proportions belong to slots in each native desktop/monitor group and remain in memory. Focus and swap use the same adapted geometry; swapping windows keeps slot proportions. A change in eligible group membership resets that group to an even grid. Floating, minimized, maximized, paused, ambiguous-desktop, cross-monitor, and interrupted gestures do not train the layout. Work-area changes during a gesture discard that gesture. A 64-physical-pixel cell floor where space permits prevents collapsing a neighboring cell; this is not application-specific minimum-size discovery. Applications that reject a requested size remain a compatibility limitation.

Версия 1.3.1 не добавляет потоков, хуков или второго таймера. Существующий таймер временно ускоряется с 250 до 33 мс на время подтверждённого жеста; WinEvents ограничивают его начало и конец. Определение минимальных размеров каждого приложения и сохранение раскладок между запусками не входят в эту версию.

#### Преобразования рядов и колонок (1.3.2)

Если при расширении окно пересекает середину соседнего ряда, ему выделяется полная левая или правая колонка — со стороны его исходной ячейки. Аналогично пересечение середины соседней колонки выделяет верхнюю или нижнюю строку. Небольшой resize сохраняет прежнюю структуру. При изменении угла выбирается большее относительное пересечение; выбранная сторона фиксируется до конца жеста, поэтому движение обратно через порог не вызывает скачков между схемами.

Например, при расширении верхнего правого браузера вниз он занимает правую колонку во всю высоту, редактор остаётся слева сверху, а прежнее широкое нижнее окно — слева снизу. Остальные слоты сохраняют относительный порядок: рядом с полной колонкой они располагаются вертикально, рядом с полной строкой — горизонтально. Это одно разбиение на выделенную полосу и оставшуюся сетку, а не произвольное дерево вложенных областей. Следующий большой жест может выбрать другую полосу. Последующие небольшие жесты меняют её ширину/высоту либо пропорции оставшихся ячеек.

Предпросмотр меняет только соседей; активное окно заполняет выделенную полосу после отпускания мыши. Перестройка пока эвристическая, не определяет ограничения конкретных приложений и сбрасывается при изменении состава группы, как обычные пропорции. Focus и swap используют ту же геометрию, а swap сохраняет пропорции слотов.

#### Плавающий передний слой (1.3.2)

Alt+Shift+Space выводит окно из сетки на штатный Windows-слой topmost, поверх обычных окон. При переходе окно центрируется на текущем мониторе; каждое измерение ограничивается 70% рабочей области, без увеличения уже маленького окна. Затем его можно свободно двигать и менять размер. Повторное Alt+Shift+Space или Alt+T возвращает его в сетку и восстанавливает исходный topmost-признак.

При обычном завершении Organazio запрашивает восстановление исходного слоя всех живых учтённых плавающих окон, не меняя их размеров. При отказе Windows восстановление не гарантировано; ошибка выводится в диагностику. Принудительное завершение процесса или сбой не выполняют обычную очистку. Исходно topmost-приложения остаются такими. Другие topmost-окна и системные интерфейсы могут находиться выше; безопасный рабочий стол Windows не затрагивается.

## Startup

При запуске 1.3.3 в центре рабочей области монитора под курсором появляется логотип с контуром вокруг букв, без общей прямоугольной подложки. Он не активируется, не перехватывает мышь и не входит в сетку. Логотип исчезает только после непрерывной секунды успешных наблюдений раскладки на существующем таймере: снимок и группа должны быть стабильны, а фактические DWM-границы каждого плиточного окна совпадать с целевыми в пределах двух пикселей. Принятая асинхронная команда перемещения сама по себе не считается успехом.

Ошибка, пауза, жест изменения размера, изменение контекста или пропуск проверок дольше 500 мс начинают подтверждение заново. Проверки прекращаются после первого успешного закрытия логотипа. При постоянном отказе размера или неизвестном рабочем столе логотип не исчезает по тайм-ауту; можно исправить состояние, вывести проблемное окно из сетки или завершить Organazio через Alt+Shift+E. При нормальном выходе или ошибке инициализации стартовое окно освобождается. Это не гарантия совместимости с произвольным приложением.

Organazio never installs itself automatically. To launch it after signing in, use `Win+R` → `shell:startup` and create an `Organazio.lnk` shortcut to the extracted executable. This runs as the current user, not as a service.

Keep the executable at the shortcut's target location. A developer shortcut pointing into `target\release` stops working after `cargo clean` or moving the project. To disable startup, remove only `Organazio.lnk`; use Alt+Shift+E to stop the running instance.

## Build

### MSVC

Install Rust stable for MSVC and Visual Studio Build Tools with C++ tools and the Windows SDK.

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
.\target\release\organazio.exe
```

### GNU without MSVC

The GNU Rust toolchain may lack the DWM/UXTheme import libraries, and its GCC linker may fail on Unicode paths. The following commands use Rust's bundled LLVM linker and generate import libraries for the real system `dwmapi.dll` and `uxtheme.dll`. They do not generate or replace DLLs.

Install `stable-x86_64-pc-windows-gnu` first. For an isolated installation, set `RUSTUP_HOME` and `CARGO_HOME` and invoke cargo/rustup using their full paths.

```powershell
$sysroot = (& rustup run stable-x86_64-pc-windows-gnu rustc --print sysroot)
$lld = Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe'
$native = Join-Path $PWD 'target\bootstrap'
New-Item -ItemType Directory -Force $native | Out-Null
"LIBRARY dwmapi.dll`nEXPORTS`nDwmGetWindowAttribute`nDwmSetWindowAttribute" |
    Set-Content -Encoding ascii (Join-Path $native 'dwmapi.def')
& $lld -flavor link /lib "/def:$native\dwmapi.def" /machine:x64 "/out:$native\libdwmapi.a"
"LIBRARY uxtheme.dll`nEXPORTS`nSetWindowTheme" |
    Set-Content -Encoding ascii (Join-Path $native 'uxtheme.def')
& $lld -flavor link /lib "/def:$native\uxtheme.def" /machine:x64 "/out:$native\libuxtheme.a"
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "-Lnative=$native", '-Clinker-flavor=ld.lld', "-Clinker=$lld"
) -join [char]31
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
```

Flags apply only to the current shell. Use `Remove-Item Env:CARGO_ENCODED_RUSTFLAGS` to restore the normal build configuration.

## Design and source layout

```text
Organazio/
  README.md               public documentation, design, roadmap, artwork prompt
  LICENSE                 MIT license
  Cargo.toml / Cargo.lock single dependency-free Rust package
  build.rs                embed the application icon as a Windows resource
  assets/
    organazio.svg         original editable vector mascot
    organazio-readme.png  owner-provided README illustration
    organazio.png         preview of the executable's vector icon
    organazio.ico         multi-resolution Windows icon
  src/
    main.rs               entry point
    model.rs              pure geometry, window ordering, unit tests
    shortcuts.rs          shared action/binding registry, help rows, localization
    theme.rs              pure appearance selection, palettes, contrast tests
    windows.rs            Win32/COM, events, hotkeys, native panel, layout application
```

The implementation stays in one package. No plugin engine or unnecessary abstraction layers. Tests live next to their code. The optional local `AGENTS.md` is ignored and not part of the published documentation.

### Contracts and reuse

#### Уточнение 1.3.3: прозрачные отдельные объекты и кнопка Esc

Требования: у стартового логотипа и Home отсутствует общая прямоугольная подложка; между буквами/отдельными кнопками виден настоящий рабочий стол. Логотип имеет контур непосредственно вокруг букв. Каждая кнопка сохраняет собственную закруглённую плашку и обводку, чтобы весь её центр оставался кликабельным. Справка «Клавиши» сохраняет сплошную панель. Крестики удаляются с обеих страниц; «Esc — Закрыть» на Home и «Esc — Назад» в справке становятся настоящей нативной кнопкой и повторяют действие клавиши Esc.

Структура прежняя: `theme.rs` выбирает цвет-ключ, не совпадающий с используемыми цветами палитры, и контрастный контур wordmark; `windows.rs` переиспользует существующие HWND, сообщения, кисти и painter. Нативный Win32 `LWA_COLORKEY` убирает только фон стартового окна и Home, без размытия, общего изменения прозрачности или затемнения экрана. На странице справки layered-режим отключён. Вырезанные области пропускают мышь; внутренние области отдельных кнопок остаются непрозрачными и принимают нажатия. Растер wordmark состоит из целочисленных блоков, поэтому у цветового ключа нет сглаженных цветных краёв.

Контракты: `Palette::transparency_key` не совпадает с фоном/текстом/подложкой/границами/вторичным текстом; `PanelTheme::surface` возвращает общую кисть сплошной панели либо кисть цвета-ключа. `PanelWindow::show_page` переключает layered-флаг и нативную внешнюю рамку до позиционирования; `apply_theme` обновляет ключ после изменения палитры. `draw_wordmark` сначала рисует расширенный контур всех блоков, затем исходные блоки. `draw_tile` заполняет только закруглённую форму кнопки, оставляя её углы цветом-ключом на Home. Бывший ID крестика становится `ESC_ID`: доступная подпись содержит Esc и действие страницы, а единый `escape` обслуживает клавиатуру и кнопку. Лишний статический footer удаляется, чтобы не было двух источников поведения.

Проверка проектирования: остаётся один HWND для Home/справки и отдельный неактивируемый стартовый HWND; новых зависимостей, потоков, таймеров и исходных файлов нет. Контур и кнопки не должны случайно совпадать с ключом, в том числе в системной палитре. Прозрачные промежутки не превращаются в невидимую блокирующую панель. Нативные тесты проверяют actual layered-флаги/ключ, отсутствие внешней рамки на Home, сплошную справку после перехода, закрашенные центры кнопок и вырезанные углы/промежутки, контур букв, доступный текст и BM_CLICK кнопки Esc. Секундное подтверждение готовности не меняется. После тестов отдельная сборка `target/preview-1.3.3-transparent` запускается вместо штатно завершённой текущей 1.3.3; автозагрузка и публикация не меняются.

#### План 1.3.3: меню по образцам и индикатор готовности

Требования: отдельное нативное главное меню с крупным логотипом, двумя контурными кнопками «Клавиши»/«Пауза» и центрированной кнопкой «Выход» ниже; справка — центральная панель с разделами «Навигация», «Расположение», «Окно», «Управление» и сочетаниями в рамках. Контурные монохромные значки вместо эмодзи. Без затемнения рабочего стола, размытия, анимаций, скриншотов или фоновой имитации приложений: эффекты отложены до 1.4. Автотема Windows и высокая контрастность сохраняются. Esc из справки возвращает в меню, крестик скрывает интерфейс; меню по-прежнему открывается у курсора, справка — по центру текущего монитора.

Файловая структура прежняя: `shortcuts.rs` — группировка и локализация на основе `BINDINGS`; `theme.rs` — общий логотип/палитра; `model.rs` — чистое секундное подтверждение готовности; `windows.rs` — нативный рисунок, доступные подписи, раскладка контролов, стартовый индикатор и проверка DWM-границ. `Cargo.toml`/`Cargo.lock` — версия 1.3.3. Один пакет, поток и таймер сохраняются; новых исходных файлов, фреймворков и зависимостей нет.

Контракты: `help_sections(language)` группирует строки существующего реестра без копирования сочетаний; ОС-сочетания остаются явно помеченными. `draw_shortcuts` рисует группы, подписи и рамки в одном нативном статическом контроле с полным доступным текстом; `draw_tile` переиспользует один контурный painter и стандартную механику BUTTON. `PanelWindow::layout` задаёт адаптируемые к рабочей области размеры 640×400 и 1100×720 логических пикселей, обновляя кэшированные шрифты. Общая функция рисования wordmark используется в меню, справке и стартовом окне.

`StartupGate::observe(now_ms, successful)` хранит начало непрерывной серии успешных наблюдений, сбрасывается при неуспехе и разрешает закрыть логотип только через 1000 мс. `State::layout_verified(desktops)` сверяет текущий снимок, применённую сетку, состояние паузы/жеста и фактические DWM-прямоугольники всех плиточных окон с допуском два пикселя; неизвестный контекст или отказ размера означает неуспех. Проверка выполняется только пока виден стартовый логотип, после обычного `refresh` на существующем таймере.

`StartupWindow` — отдельное маленькое нативное tool-окно с логотипом, по центру монитора под курсором, topmost/no-activate, с пропуском мыши. Оно не участвует в сетке и не становится источником определения рабочего стола. Показ после получения mutex, DPI, COM и аварийных горячих клавиш, но перед первой раскладкой; ошибки инициализации не оставляют окно висеть. Нет автоматического тайм-аута, ложного успеха от принятой асинхронной команды или закрытия по Esc. При постоянном отказе размера индикатор остаётся до нормального выхода. Пауза/изменение рабочего стола/состава группы прерывают непрерывное подтверждение; Alt+Shift+E остаётся доступен.

Проверка проектирования: не перехватывать foreground ради splash; не двигать активное окно resize; не менять геометрию 1.3.2. У панели должен быть верхний слой, чтобы плавающие topmost-окна не перекрывали её. Полностью непрозрачное стартовое окно может использовать нативный layered-флаг только для пропуска мыши, без визуального эффекта прозрачности. Тесты: покрытие и уникальность групп клавиш, RU/EN, отсутствие дублирования сочетаний, порог 999/1000 мс и сброс, сравнение границ, все темы, геометрия контролов/доступные подписи/команды, отсутствие активации и своевременная очистка собственного скрытого стартового HWND. Реальные окна пользователя не затрагиваются тестами. Новая сборка — `target/preview-1.3.3`; установка и публикация требуют отдельного одобрения.

#### План 1.3.2: преобразования сетки и плавающий слой

Требования: при достаточно большом расширении верхнего правого окна вниз оно занимает правую колонку целиком; прежнее нижнее окно остаётся слева снизу, а верхнее левое — слева сверху. Аналогичные преобразования работают зеркально для всех четырёх направлений роста. Порог — пересечение середины ближайшего соседнего ряда/колонки; одно выбранное преобразование фиксируется до конца жеста. Во время жеста активное окно остаётся под управлением приложения/мыши; заполнение всей выделенной полосы завершается после отпускания.

Файловая структура прежняя: чистые преобразования и геометрия плавающего окна — `model.rs`; Win32, сеанс жеста и восстановление слоя — `windows.rs`; документация — здесь; версия 1.3.2 — `Cargo.toml` и `Cargo.lock`. Новых зависимостей, потоков, хуков, настроек запуска и файлов исходного кода нет.

Контракты: `GridLayout::promotion_direction(area, index, before, after, gap)` выбирает сторону полной полосы по положению исходной ячейки и направлению фактического роста, игнорируя обычное перемещение и внешние границы. `promote(area, index, direction, after, gap)` выделяет активному слоту полную боковую колонку либо верхнюю/нижнюю строку; остальные слоты сохраняют относительный порядок и заполняют оставшуюся область, в колонке — преимущественно по вертикали. У модели появляется необязательное разбиение на выделенный слот и оставшуюся сетку; исходный взвешенный расчёт переиспользуется для обеих частей, с защитным минимумом и зазорами. `cells` по-прежнему возвращает прямоугольники в порядке исходных слотов, поэтому focus/swap/применение не получают второй геометрии. `resize` поддерживает как обычную сетку, так и разделённую. `ResizeSession::layout_at` хранит выбранную сторону только в сеансе и считает все кадры от исходной модели.

`floating_rect(work, current)` центрирует окно, ограничивая каждое измерение 70% рабочей области без увеличения маленького окна. Таблица плавающих окон хранит HWND/PID и исходный topmost-признак. Переход в плавающий режим применяет позицию и topmost только к проверенному текущему окну; возврат в сетку сначала восстанавливает исходный слой. Нормальное завершение менеджера также восстанавливает слои живых учтённых окон, не меняя их размеров. При отказе Windows запись сохраняется до повторного возврата или завершения; разрушенные HWND удаляются без операций над переиспользованным дескриптором.

Проверка проектирования: один процесс и единственный таймер 33/250 мс сохраняются. Новая структура ограничена геометрической моделью, не заменяет диспетчер окон или виртуальные столы. Преобразование не запускается от событий собственных соседей и не меняет порядок HWND. Неоднозначный контекст отменяет жест как прежде. Активное окно не двигается в предпросмотре, при выходе за порог не обещается мгновенное заполнение полосы до отпускания. Системные окна и другие topmost-приложения могут оказаться выше плавающего слоя; безопасный рабочий стол Windows не затрагивается. Принудительное завершение процесса не гарантирует восстановление слоя. Тесты охватывают четыре стороны, углы, порог, фиксацию, повторные жесты, порядок, отсутствие пересечений, ограничение размеров, отрицательные координаты и восстановление слоя только на собственном скрытом тестовом окне. Работающий 1.3.1 не заменяется; публикация 1.3.2 требует отдельного разрешения.

#### План 1.3.1: закрытие панели и интерактивная подстройка

Требования: крестик на обеих страницах скрывает только панель; отдельная плитка «Выход» на главной странице завершает менеджер. Существующие горячие клавиши сохраняются. Соседи подстраиваются во время изменения размера, а окно под мышью менеджер не перемещает до окончания жеста.

Файловая структура не меняется: `windows.rs` содержит команды панели, сеанс жеста и единственный Win32-таймер; `model.rs` сохраняет чистую геометрию и получает регрессионные тесты предпросмотра; `shortcuts.rs` сохраняет общий реестр действий. Версия пакета в `Cargo.toml` и `Cargo.lock` — 1.3.1.

Контракты и переиспользование: `ResizeSession` хранит исходный `GridLayout`, исходные границы и последний предпросмотр. `preview(after)` всегда клонирует исходную сетку и вызывает существующий `GridLayout::resize`, исключая накопление одной и той же дельты. `State::update_resize` проверяет контекст, вычисляет предпросмотр и применяет только изменившиеся целевые прямоугольники соседей через существующий `position`; итоговый жест использует тот же расчёт. Начало жеста проверяется по совпадению текущего снимка с применённым, а не по общему флагу `dirty`. Отдельный ID крестика не входит в `MENU_ACTIONS` и не может стать `Action::Exit`.

Имена реализованных методов: `ResizeSession::layout_at(after)` вычисляет сетку, `neighbor_updates(cells)` исключает активное окно и неизменившиеся цели, `State::can_begin_resize(current)` проверяет применённый снимок независимо от очереди событий. Исходный прямоугольник берётся из ячейки последней применённой сетки, не из запоздалого замера начала жеста.

Проверка проектирования: один поток, существующие хуки и один таймер сохраняются; во время жеста интервал таймера 33 мс, вне жеста 250 мс. События собственных перемещений лишь помечают состояние, но не запускают рекурсивную раскладку. Проверки HWND/PID, рабочего стола, монитора, рабочей области и состава/порядка группы обязательны; неоднозначный контекст отменяет обучение. Обычное перемещение не меняет веса. Предпросмотр не переносит исходный снимок и не обучается на соседях. Минимальные размеры приложений остаются ограничением. Тесты не управляют живыми окнами пользователя; установка и публикация не входят в эту правку.

- `grid(area, count, gap) -> Vec<Rect>` создаёт начальные равные пропорции через `GridLayout::new(count).cells(area, gap)`; управляемые группы сохраняют собственный `GridLayout`. Макет интерфейса 1.3.3 отделён от геометрии плиточных окон.
- `GridLayout::cells(area, gap)` deterministically partitions rows and each row's columns using integer weights, fills incomplete final rows, clamps gaps, and rejects impossible density. Focus, swap, and layout application all use these same cells.
- `GridLayout::resize(area, index, before, after, gap) -> bool` converts a completed size change into at most one internal column seam and one row seam. It ignores translation-only changes, clamps transfers to the adjacent pair and a protective size floor, and stores pixel-derived weights rather than desktop coordinates. It does not know HWNDs or move windows.
- `Group::reconcile(observed)` shares the existing stable ordering helper and resets proportions only when membership changes; swaps leave proportions intact. One map owns order and proportions together for each `(desktop GUID, monitor)`.
- `State::begin_interaction(hwnd, desktops)` captures a resize candidate only from a successfully applied, stable current group, including HWND/PID, desktop, monitor, work area, slot order, and initial visible bounds. `finish_interaction` validates the same context again before adopting the final bounds. These methods only update state; the stabilized refresh performs movement.
- `neighbor(rects, index, direction) -> Option<usize>` selects a directional neighbor by center distance with a cross-axis penalty. Both focus and swapping share this function.
- `reconcile(order, observed)` preserves the relative order of surviving windows, appends new ones, and drops absent ones. It is called independently for each desktop/monitor pair.
- `DesktopManager::new/current/contains/desktop` wraps the documented COM interface on the message-loop thread. Unknown membership is never interpreted as permission to move a window.
- `manageable` centralizes ordinary-window eligibility for enumeration and commands. Maximized windows remain eligible for explicit restoration but not automatic tiling.
- `snapshot` collects eligible visible windows on one inferred desktop, their identities, monitors, and work areas. COM/DWM errors or a changed desktop invalidate the snapshot.
- `refresh` waits for two matching snapshots, updates only the current desktop's groups, builds the grid, and rechecks membership before applying positions. Other desktop orders survive switching.
- `command(Action)` uses the shared grid and neighbor functions. Close sends asynchronous `WM_CLOSE`, never forcibly terminates an application. Pause and exit remain independent of current-window eligibility.
- `monitor_area` checks work areas at idle without global enumeration.
- `run` owns COM, hooks, hotkeys, the timer, and message dispatch on one thread. WinEvent callbacks only post events; they do not mutate layout state.
- `Action` and `BINDINGS` in `shortcuts.rs` are the shared source of truth for hotkey registration, dispatch, and help content. Each action owns its emoji and English/Russian description. `help_rows(language)` groups aliases from the registry; the two native Windows desktop shortcuts are explicitly listed as OS-owned.
- `Language::from_langid` maps the primary language of `GetUserDefaultUILanguage` to Russian or English. Localization is selected when the panel opens, without reading files or calling a service.
- `PanelWindow::open_home` captures the current cursor and monitor on every menu opening, including Back and Escape. `toggle` shares that path. `popup_rect(work, cursor, size)` centers the fitted menu on the newly captured cursor; `centered_rect` always centers a newly opened shortcut view in its work area. Both share the pure size/edge clamping in `rect_at`. No gap, above-cursor fallback, or return-position cache is kept.
- `open_shortcuts` refreshes the menu's current monitor before centering. Manual shortcut-window positions are not reused on another opening. A separate layout pass refreshes child geometry and DPI-scaled fonts without repositioning a window the user is dragging.
- `PanelWindow::show_page` переиспользует один topmost HWND и переключает видимые контролы; `layout` вписывает макеты 640×400/1100×720 в рабочую область. Три шрифта кэшируются по фактическому масштабу макета. Нативные owner-drawn BUTTON сохраняют доступные подписи, индикаторы фокуса и стандартную механику клавиатуры/нажатий.
- В 1.3.1 Home имеет размер 368×170 логических пикселей: существующий `grid` располагает три действия в двух рядах. Пятый нативный контрол — независимый крестик с доступным текстом «Закрыть панель»; он виден на обеих страницах, тогда как плитка «Выход» — только на Home.
- `ensure_fonts` reuses fonts across pages and repeated openings at the same DPI. `show_page` never activates a hidden panel; only explicit invocation shows and activates it, so offscreen rendering tests do not steal focus.
- `PanelWindow::dismiss_key` returns from Shortcuts to Home or hides Home on Escape, after drag cancellation has had priority. `hide` restores only a live current-desktop window and only if our panel owned foreground activation. Losing activation hides without stealing focus. DPI changes preserve the dragged position and refresh child layout.
- `MENU_ACTIONS` shares the existing `Action` enum. A single `dispatch_action` handles both hotkeys and menu commands, including pause state and shutdown. Owner-draw callbacks only paint or post commands; they do not mutate the manager.
- `ActionSource` and `Action::dismisses_panel` make dismissal explicit: immediate menu actions hide first, navigation does not, and global bindings keep their existing behavior. No delayed-close timer is introduced.
- `PanelWindow::handle_pointer` captures only presses targeting the root, wordmark, or footer; never buttons or the table. `drag_position` computes physical-coordinate offsets. Moving uses `SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE` on our HWND only. Mouse-up releases capture without caching a return position; capture loss, cancellation, hide, destruction, and Escape cannot leave it stuck.
- `WM_DPICHANGED` applies the OS-suggested rectangle and queues a child-layout refresh instead of hiding the panel or recentering it. Shared callback state carries a pending-layout flag; the main loop performs the safe Rust-side update. Our existing WinEvent subscriptions skip our own process so popup movement cannot trigger application retiling.
- Native dialog translation is restricted to keyboard messages. Menu-command, appearance, timer, and other application messages must reach the main dispatcher instead of being consumed by `IsDialogMessageW`.
- The panel is recreated if its existing HWND belongs to another native desktop, rather than relying on undocumented desktop APIs or retaining a tool window on the wrong desktop.
- `Theme::from_settings` gives High Contrast priority, maps `AppsUseLightTheme` values 0/1 to dark/light, and falls back to system colors for missing or invalid values. `Palette::for_theme` owns reusable RGB colors and remains independent of Win32.
- `system_appearance` reads the current user's app-color preference with `RegGetValueW` and checks High Contrast using `SystemParametersInfoW`. It never writes registry or system settings.
- `PanelTheme` owns reusable background/header brushes and interior-mutable palette data shared with native callbacks through a stable `Rc` allocation. The parent HWND's user data is valid until the parent and all children have been destroyed.
- `PanelWindow::refresh_theme` applies the same palette to both pages and requests the documented DWM dark non-client appearance. It runs on open or queued setting/theme notifications, not the layout timer.
- `apply_theme` is the shared application path for automatic appearance and the opt-in hidden-window integration test. The test renders both palettes without changing Windows preferences or running the tiling manager.
- В 1.3.3 `help_sections` распределяет общий реестр по четырём разделам, а owner-drawn STATIC рисует подписи и сочетания в рамках. Доступный текст включает все разделы и строки. Старый ListView и его FFI-структуры удалены. Общие `draw_wordmark`, `draw_key`, `rounded_frame` и контурный painter значков не создают GDI-объекты на каждом кадре; высокая контрастность использует системный цвет текста и границ.
- Panel fonts and child windows are reused while open, refreshed on the next opening, and released when the manager exits. Initialization failure reports an error without stopping window management. Our process's windows are already excluded from tiling. The help action is dispatched before paused/desktop-dependent commands.
- `build.rs` reads the checked-in ICO, validates its directory and bounds, packages its images and group directory into a standard Windows `.res`, and passes it to the linker. It also embeds a small Common Controls v6 manifest for the native UI. The build remains dependency-free and does not need a resource compiler. The executable currently uses the simplified vector icon; the README uses the owner's separate illustration.

### Safety review

The 1.3 design keeps the existing files: `model.rs` gains weighted grid geometry and exhaustive pure resize tests, while `windows.rs` replaces separate ordering entries with group-owned order/layout and records validated gesture context. `shortcuts.rs`, `theme.rs`, and the native panel remain unchanged. Review: do not infer resizing from ordinary location events or from size changes generated by layout itself. Only a matching system move/size start/end pair can adopt proportions, and only on the same live HWND/PID, desktop, monitor, area, unchanged membership/order, with no pause/maximize/minimize in between. Destroy and pause invalidate the candidate. A release/cancellation with unchanged dimensions must preserve weights. Existing desktop rechecks, DWM frame correction, snapshot stabilization, and non-activating positioning remain mandatory. Test pure geometry, all four edges/corners, uneven rows, clamping, cumulative resizes, context invalidation, and adapted focus/swap; do not exercise live user-window resizing or deploy/publish without approval.

A resize candidate also requires the initial visible DWM frame to match its current slot within two pixels; a window that rejected the previous layout is not used to train proportions. Unknown or changing context is discarded rather than guessed. The model's non-overlap guarantee applies to target rectangles; an application can still reject its assigned size.

В 1.3.1 проверка начального DWM-прямоугольника выше заменена исходной геометрией последней применённой сетки: доставка события начала асинхронна, поэтому фактическое окно к этому моменту уже может измениться. Флаг `dirty` также не является основанием отказать при неизменном снимке. Совпадение применённого снимка и проверка контекста сохраняются. Приложения, отвергающие размер ячейки, по-прежнему не имеют гарантии корректной подстройки; универсальное определение их ограничений не реализовано.

The 1.2.3 design changes no file structure: `windows.rs` owns compact placement and painting, while the existing `model::grid` supplies two equal-width columns and `shortcuts::MENU_ACTIONS` retains the three stable command IDs. `layout` positions only the first two actions in the Home row and positions Exit separately on both pages. `draw_tile` uses an inline icon/label for those actions, an arrow for Back, and a × for Exit while retaining localized accessible Exit text. `populate` reserves heading space for corner controls. Review: the corner × dispatches the existing `Action::Exit` through the same immediate-dismissal path; `WM_CLOSE`, Esc, capture cleanup, cursor centering, automatic themes, and localization do not change. Native tests must cover small row dimensions, equal full-width columns, heading/Exit separation, page visibility, accessible Exit text, button-command routing, and hidden rendering. Do not execute Exit against the user's live manager as a test or publish 1.2.3 without separate approval.

The 1.2.2 design keeps the existing file structure: `model.rs` owns cursor-centered placement, `theme.rs` holds the original fixed block-letter bitmap, and `windows.rs` owns its native painter and cached fonts. `draw_wordmark(item, theme)` paints the existing accessible static heading via `WM_DRAWITEM`; it neither allocates GDI resources per frame nor changes input behavior. The same heading remains draggable on both pages. One cached Consolas font serves labels, hints, and the table; a separate emoji font serves tile icons. Review: no font downloads, embedding, animation, new dependencies, global hooks, or changes to theme/language selection. Verify center placement, negative coordinates, edge clamping, undersized work areas, native rendering in all palettes, and font reuse before replacing the running build. Publication requires separate approval.

No undocumented Explorer COM vtables, fake desktop hiding, automatic focus stealing during layout, hidden autostart installation, or global layout across all desktops. Desktop state uses GUIDs, not mutable ordinal numbers. Reused HWNDs with changed PIDs do not inherit floating state. Resource cleanup releases hooks, hotkeys, timers, COM references, and the single-instance mutex. DPI-awareness setup failure aborts startup rather than mixing virtualized and physical coordinates.

### Verification

Нативный opt-in тест создаёт только собственные скрытые окна: меню, справку и стартовый логотип. Он проверяет все палитры, контурные границы, доступные подписи разделов и кнопок, кэширование шрифтов/кистей, геометрию, видимость, команды и уведомления темы. Стартовый HWND проверяется на no-activate/topmost/пропуск мыши, игнорирование WM_CLOSE, секундное подтверждение и освобождение ресурсов. Тест не регистрирует горячие клавиши, не запускает плиточную раскладку, не активирует свои окна, не перемещает пользовательские окна и не меняет настройки Windows:

```powershell
cargo test native_panel_palettes -- --ignored --test-threads=1
```

For visual review, `ORGANAZIO_TEST_ARTIFACTS` may point to a temporary directory; the native test exports only its own hidden-panel renders there. It never captures the user's desktop.

The initial prototype passed formatting, Clippy with `-D warnings`, and seven unit tests on Rust 1.100.1, `x86_64-pc-windows-gnu`. Tests cover grid bounds and overlap, negative monitor coordinates, tiny work areas, incomplete rows, directional neighbors, ordering, unique bindings, emergency controls, and FFI structure sizes. They do not validate real desktop transitions.

The process was subsequently launched for interactive testing. No complete results for desktop-switch correctness, DPI, Explorer restarts, UAC, or resource consumption have been recorded.

The branded Organazio release build also passed formatting, all seven tests, and warning-free Clippy. Its executable icon was extracted and inspected, and its PE imports were checked to contain only Windows system libraries. The renamed process was started successfully and the local startup shortcut was migrated. None of these checks substitute for the desktop-switch compatibility matrix.

The local Alt+H update passed formatting, warning-free Clippy, release compilation, and ten tests, including help coverage of every binding, alias grouping, Russian/English translations, language fallback, and native structure sizes. An interactive check found 18 native table rows and correctly selected Russian for Windows UI language `0x0419`; a panel-only capture confirmed readable text and emoji glyphs. Escape was delivered to the list control and the panel was subsequently hidden while the manager remained alive. Desktop transitions with the panel, other DPI settings, pause interaction, and other UI languages still need interactive coverage. Synthetic thread messages may be denied foreground activation by Windows; no foreground-lock restrictions are bypassed.

Version 1.1.0 passed formatting, warning-free Clippy, release compilation, 14 regular tests, and the separately invoked native appearance test. The native test checks painted title, table, footer, and header backgrounds in light/dark/system-color palettes, native table text colors, brush reuse, and delivery of a setting-change notification. The installed v1.1.0 process started successfully and its table background matched the existing Windows dark-app preference. Windows appearance settings were not changed during verification. Real High Contrast transitions and a full multi-monitor/DPI compatibility matrix remain manual-test work.

Version 1.2.0 passed formatting, warning-free Clippy, release compilation, 17 regular tests, and the separately invoked native panel test. New checks cover cursor anchoring and edge clamping, the shared three-action menu, resume labels, page-specific control visibility, cached fonts, queued native button commands, and both pages' light/dark/system-color rendering. A regression test prevents dialog navigation from consuming application commands. Offscreen Home and Keys renders were visually inspected. The installed process was also checked for cursor-relative placement, pause/resume with state restoration, and Keys → Back navigation through its native command path; the same HWND and original placement were retained. These checks do not replace comprehensive keyboard, multi-monitor/DPI, or desktop-transition testing.

The unreleased 1.2.1 iteration passed formatting, warning-free Clippy, release compilation, 20 regular tests, and the native hidden-panel test. Added checks cover immediate-action dismissal policy, unconditional help centering, physical drag offsets, exclusion of interactive controls from drag initiation, cancellation state, fresh cursor sampling when returning to the menu, and in-place layout after a simulated DPI notification. Back, Escape, and Alt+H reuse the same menu-opening method without a return-position cache. Hidden tests do not acquire mouse capture or activate the window. Real mouse gestures, capture loss during user interaction, and cross-monitor DPI dragging still require manual verification. No 1.2.1 tag or release is created automatically.

Version 1.2.2 passed formatting, warning-free Clippy, release compilation, 20 regular tests, and the native hidden-panel test. Cursor-centered geometry covers negative monitors, odd dimensions, all-edge clamping, oversized panels, invalid sizes, and extreme cursor coordinates. Hidden native rendering checks the wordmark in light, dark, and system palettes on both pages, shared terminal-font handles, and the same centered placement contract used on return from help. The updated Home rendering was visually inspected, and the owner approved the installed build after interactive use. These checks do not replace comprehensive multi-monitor/DPI testing.

Version 1.2.3 passed formatting, warning-free Clippy, release compilation, 21 regular tests, and the opt-in native hidden-panel test. Added checks cover equal compact columns and narrow gaps, reduced Home dimensions, Exit visibility on both pages, separation from the wordmark, localized accessible Exit text, and unchanged command delivery. Light/dark Home and dark help renders were visually inspected. Tests distinguish the panel's native border from its client area when checking margins. The owner approved the installed build after interactive use. The live manager was not exited through × as part of the hidden tests; comprehensive keyboard/mouse and multi-monitor/DPI checks remain necessary.

Version 1.3.0 passed formatting, warning-free Clippy, release compilation, 30 regular tests, and the native hidden-panel test. New checks cover left/right and top/bottom transfers, all four internal corners, negative monitor coordinates, incomplete rows, translation/cancellation, protective clamping in both directions, proportional scaling, repeated resizes with bounds/non-overlap invariants, membership resets, swap preservation, and rejection of changed desktop/monitor/work-area/PID/order context. These tests do not execute real system move/size gestures, resize live user applications, or prove application-specific minimum-size compatibility. Native panel regression checks still pass. The build was installed and started successfully, and publication was explicitly approved by the owner; comprehensive live gesture testing is not recorded here.

Локальная версия 1.3.1 прошла форматирование, Clippy со строгим запретом предупреждений, 33 обычных теста, отдельный тест скрытой нативной панели и release-сборку. Регрессии проверяют начало жеста при отложенных событиях расположения, отказ при изменённом контексте, абсолютный и обратимый предпросмотр, исключение активного окна и повторных одинаковых целей из перемещений, отдельный ID крестика, видимость и локализованную подпись контролов, доставку всех пяти команд панели. Живые окна пользователя не перемещались; программу не заменяли и не публиковали. Реальные жесты, субъективная плавность, минимальные размеры приложений и нагрузка во время resize требуют ручной проверки.

После запуска владелец одобрил 1.3.1, разрешил публикацию, и релиз `v1.3.1` опубликован с EXE, ZIP и SHA256SUMS.txt. Это не является одобрением следующей версии.

Локальная 1.3.2 прошла форматирование, Clippy с `-D warnings`, 41 обычный тест, отдельный нативный тест и release-сборку. Новые проверки воспроизводят геометрию случая со скрина, зеркальные направления расширения, строгий порог середины соседа, выбор при угловом resize, фиксацию преобразования в одном жесте, повторные изменения выделенной полосы и оставшихся ячеек, сохранение геометрии при swap и сброс при изменении состава. Проверки границ и отсутствия пересечений выполняются для разных количеств/индексов окон и больших дельт. Геометрия плавающего окна проверяется на отрицательных координатах, ограничении 70%, центрировании и отсутствии увеличения маленьких окон. Нативный тест меняет topmost только у собственного скрытого HWND и проверяет восстановление обоих исходных состояний при очистке менеджера, отказ при неверном PID, неизменность позиции, видимости и foreground.

Для 1.3.2 использован отдельный каталог сборки `target/preview-1.3.2`, чтобы не перезаписывать EXE работающей 1.3.1. Автозагрузка не менялась. Версия 1.3.2 не запускалась на пользовательских окнах и не публиковалась; реальные переходы tiled/floating, эвристика на разных приложениях, ограничения минимальных размеров и плавность требуют ручной проверки.

Затем 1.3.2 была запущена вместо штатно завершённой 1.3.1. Процесс работал; владелец одобрил публикацию 1.3.2. Это не заменяет полную матрицу совместимости и не разрешает публикацию следующей версии.

Релиз `v1.3.2` опубликован с EXE, ZIP и SHA256SUMS.txt после явного разрешения владельца.

Локальная 1.3.3 прошла форматирование, Clippy с `-D warnings`, 44 обычных теста, отдельный нативный тест и release-сборку. Проверки включают полноту/уникальность четырёх RU/EN-разделов из реестра сочетаний, секундный порог 999/1000 мс, сброс при неуспехе/пропуске/обратном времени и допуск двух пикселей по всем четырём границам. Нативный тест проверяет доступный текст, расположение и команды кнопок, кэширование ресурсов, тёмную/светлую/системную отрисовку, топологию HWND и отсутствие активации. Только собственный скрытый стартовый HWND проверяется на центрирование, topmost/no-activate/пропуск мыши, непрозрачность alpha=255, игнорирование WM_CLOSE, закрытие по искусственно заданным секундным наблюдениям и очистку при выходе. Обновление темы логотипа приходит через нативные уведомления, не опрос реестра на таймере.

Отрисовки получены только из собственных скрытых окон, без захвата рабочего стола; тёмный и светлый варианты просмотрены. Сборка находится в `target/preview-1.3.3`, работающий EXE 1.3.2 не меняется. Нативный тест не доказывает успешность живой стартовой раскладки с пользовательскими приложениями: такой запуск, поведение при отказах размеров, реальные жесты и многоэкранный/DPI-сценарий остаются ручной проверкой. Версия 1.3.3 не установлена и не опубликована.

Первый вариант 1.3.3 впоследствии запущен для ручного тестирования. По уточнению владельца общие подложки стартового логотипа и Home удалены, добавлен контур букв, крестики заменены кликабельным Esc. Исправленная сборка использует отдельный каталог `target/preview-1.3.3-transparent`; версия пакета остаётся 1.3.3. Проверены 45 обычных тестов, Clippy без предупреждений, release-сборка и отдельный нативный тест. В нативном тесте проверяются реальный `LWA_COLORKEY`, отсутствие рамки Home и layered-режима у справки, прозрачные промежутки/углы кнопок и непрозрачные кликабельные центры, контур wordmark, подписи Esc и доставка команд от `BM_CLICK` всех пяти BUTTON. Прозрачные PNG-превью получены из собственных скрытых растров по тому же цветовому ключу и просмотрены; рабочий стол не захватывался.

Исправленная сборка штатно запущена вместо предыдущей 1.3.3, без принудительного завершения и изменения автозагрузки. Процесс отвечает; при проверке только его собственных HWND стартового окна уже нет, что согласуется с завершением секундного подтверждения готовности. Внешний вид на разных реальных фонах, реальные клики и многоэкранные сценарии остаются ручной проверкой владельца. Публикация 1.3.3 не выполнялась.

Before calling a release stable, test two desktops and two monitors, rapid switching, moving windows between desktops, minimize/restore, floating and pinned windows, DPI changes, monitor reconnection, Explorer restart, pause, and exit. Save work before testing.

## Roadmap

- Затемнение экрана и другие визуальные эффекты отложены до 1.4 по просьбе владельца; в 1.3.3 их нет.

- Remove the console in release builds using the Windows subsystem, while retaining bounded file diagnostics and a visible startup-error path. Deferred at the user's request; still not implemented in v1.2.0.
- Complete and record the native desktop compatibility matrix and idle CPU/memory measurements.
- Consider configurable exclusions and bindings only after the desktop behavior is reliable.
- Evolve the Alt+H dashboard into a small Flow Launcher-like command/search surface without a webview. Version 1.2.0 adds navigation and the existing pause/exit actions, not application indexing, a search service, plugins, or an extra background process.

## Artwork

The README features the anime-style dragon illustration supplied by the project owner in `assets/organazio-readme.png`. The executable currently uses the simplified original vector drawing in `assets/organazio.svg`; its PNG preview and multi-resolution ICO are separate derived assets.

Prompt for a future, more detailed anime illustration:

> Create an original polished app icon for Organazio, a minimalist native Windows tiling window manager. Square composition, centered compact emblem. A cute confident anime baby dragon with teal emerald scales, short ivory horns, expressive amber eyes, tiny paws, head and paws popping out through a 2-by-2 grid of four rounded desktop-window tiles. The dragon's head dominates the upper middle; front paws visibly grip the top edge of the lower tiles; the grid remains instantly recognizable. Clean bold dark-navy outlines, restrained cel shading, crisp vector-like shapes, premium anime mascot design, adorable but not childish. Teal, amber, ivory, and deep navy palette. Transparent background, generous safe margins, no text, letters, watermark, existing characters, busy background, or tiny details. One finished icon, not a mockup or icon sheet. Strong silhouette at 32 pixels, beautiful at 256 pixels.

## License

[MIT](LICENSE). Copyright © 2026 dotliberty. This project is independent of GlazeWM and is not affiliated with it.
