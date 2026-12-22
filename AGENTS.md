# Contract de arhitectură și interfață

## Construirea proiectului și sursa unică de adevăr

Workspace Rust (ediția 2024, MSRV 1.96, toolchain fixat în `rust-toolchain.toml`: 1.96.1 cu `rustfmt`, `clippy` și `wasm32-unknown-unknown`). Dependențele comune se declară o singură dată în `Cargo.toml` din rădăcină și se folosesc cu `workspace = true`. Copiile din `vendor/` sunt excluse din workspace, înlocuiesc crate-ul publicat prin `[patch.crates-io]` și au fiecare un `PATCHES.md`.

| Componentă | Responsabilitate |
|---|---|
| `crates/heresia-core` | Eșantionarea sistemului fără interfață: procese, servicii, containere locale (Docker/Podman), istoric de performanță (minutul curent și istoricul înregistrat: cadre de 5 secunde, fișierele pe zile și întrebările despre trecut, în `history`), analiza statică limitată a executabilelor, controlul explicit al proceselor și serviciilor și ecranul ca țintă pentru o fereastră (`window_target`: Identify/Kill window). Nu cunoaște niciun plugin. |
| `crates/heresia-api` | Contractul pluginurilor, fără dependențe de gazdă: manifest, permisiuni și textele lor, plasări, elemente, vocabularul canvas, evenimente și operații, limitele cadrelor, rutele magistralei de servicii, validarea pură și SDK-urile Rust pentru guest. Extensiile depind doar de acest crate. |
| `crates/heresia-plugins` | Gazda pluginurilor: supravegherea workerilor, dispecerizarea, verificarea permisiunilor la fiecare operație și serviciile generice ale gazdei (`heresia`: `http`, `files`, `storage`, `history`, `time`). |
| `crates/heresia-plugin-runtime` | Procesul ajutător al unui plugin: interpretorul WASM cu limite (memorie, combustibil, stivă) și încărcătorul bibliotecilor native. Rulează în procesul pluginului, nu în aplicație. |
| `crates/heresia-render` | Rasterizează listele canvas în pixeli RGBA premultiplicați, numai în workerul extensiei, fără fereastră sau context GPU. |
| `crates/heresia-app` | Configurarea, linia de comandă, aprobarea și integritatea pachetelor, secretele în depozitul de credențiale al sistemului, diagnosticele, înregistrarea istoricului (în owner cât există o fereastră; după închiderea ei, doar dacă utilizatorul a cerut-o, în `heresia record`, un proces fără fereastră care cedează fișierele când se deschide o fereastră), ownerul care poate rămâne pornit fără fereastră (`heresia owner --serve`; `--service` când îl pornește sistemul cu sesiunea, prin managerul de sesiune al utilizatorului, din `session_service`: unitatea systemd `heresia-owner.service` pe Linux, un agent launchd pe macOS, o valoare în cheia `Run` pe Windows; setarea `keep_running`): ferestrele se atașează la el pe un socket privat al utilizatorului pe Linux, iar pe Windows și macOS pe un port loopback ales de owner, găsit într-un fișier din directorul de date al utilizatorului și deschis cu un secret (`owner_endpoint`), iar el scrie istoricul la 5 secunde cât nu e nicio fereastră, extensiile rulând doar cât e una atașată; `heresia record` rămâne calea pentru istoric când nu rulează un owner persistent; diagnoza prin `diagnostics::log` (`tracing`, `HERESIA_LOG`), adaptorul desktop al gazdei de pluginuri, cele trei programe ajutătoare (`heresia-wasm-host`, `heresia-wasm-canvas-host`, `heresia-native-host`) și, doar pe Windows, `heresia-open-key`, care deschide Heresia cu o tastă după autentificare. |
| `crates/heresia-ui` | Interfața Xen. `src/app/` ține starea și regulile bancului de lucru, fără toolkit; `src/window/` este fereastra care le desenează cu Xen. Afișează instantaneele și contribuțiile generice ale pluginurilor și compune cadrele de pixeli rasterizate în worker. Nu conține logică de business și nu calculează conținutul unui plugin. Același program, pornit de fereastră cu `notice-panel`, este panoul care anunță notificările în afara ferestrei cât ea nu este în față (doar Linux, prin X11/XWayland): copil al ferestrei, fără profil, legat de ea doar prin două pipe-uri cu linii limitate. La fel, pornit cu `graph-widget`, este un widget de grafice dus în afara ferestrei: o fereastră a lui, deasupra celorlalte ferestre, cu una sau mai multe măsurători stivuite, care desenează ce primește de la fereastră cu aceleași componente de grafic; fereastra pornește câte un astfel de proces pentru fiecare widget care nu este atașat ei (cel mult 8). Widgeturile atașate ferestrei le desenează chiar fereastra (`src/window/attached.rs`). |
| `crates/heresia-diag` | Captura opțională a crash-urilor (Linux, oprită implicit): procesul separat `heresia-diag` urmărește cu `ptrace` doar fereastra care l-a pornit și scrie un minidump local la crash sau când watchdogul anunță un blocaj. Fereastra nu conține cod de crash. |
| `xtask` | Unealta de verificare și build (`cargo xtask <task>`). |
| `plugins/` | Copii locale de lucru ale extensiilor, ignorate de git. Fiecare este un proiect Cargo separat; aplicația nu le construiește, nu le include și nu le livrează. |
| `templates/` | Șabloane de guest (`hello-guest`) din care pornește o extensie nouă. |

## Builduri de dezvoltare și structura artefactelor

- Stadiu: **prerelease de dezvoltare privat, nepublicat**. Aplicația și extensiile rămân la `0.1.0`; buildurile se identifică după commit și digestul artefactului, nu după creșteri automate de versiune.
- `./dev.sh` (→ `scripts/dev.py`) construiește, verifică și instalează versiunea desktop pe mașinile proprietarului. Nu reporni o instanță deschisă fără cerere.
- `./build.sh desktop` produce artefactele desktop optimizate; nu instalează, nu semnează și nu publică.
- `./check.sh [gate|fmt|metadata|check|clippy|test|docs|audit|bench]` rulează `cargo xtask <task>`; implicit `gate` = fmt → metadata → clippy → test → audit, oprindu-se la primul FAIL (fără `check`: clippy compilează aceleași crate-uri și ținte și nu împarte nimic cu `cargo check`, deci poarta ar compila de două ori; `check` și `docs` rămân sarcini separate). `test` rulează `cargo nextest run --workspace` (un proces pe test, toate programele de test deodată) și apoi testele din documentație cu `cargo test --doc` (verdictele PASS/WARN/FAIL/INCONCLUSIVE vin din `scripts/quality-gates.py`). `metadata` rulează fiecare `scripts/test-*.py` și `scripts/gen-docs.py --check`. Un instrument lipsă este INCONCLUSIVE și pică poarta, nu se sare în tăcere.
- `scripts/package-plugin.py plugins/<id>` construiește o extensie pentru `wasm32-unknown-unknown` și pregătește directorul pachetului (manifest, `.wasm`, `LICENSE`, `NOTICE`). Instalarea trece doar prin instalatorul aplicației (Settings sau `heresia plugin-install`), cu revizuirea și acceptarea obligatorii.
- Artefactele Cargo stau în `target/` standard; nu folosi un `CARGO_TARGET_DIR` pe `/tmp` (RAM). Un fișier salvat, un build vechi sau compilarea altei ținte nu dovedesc că artefactul curent este valid.

## Anatomia ferestrei

O fereastră este `window { bar, page { panel, … }, page { panel, … } }` (vocabularul este `heresia_api::layout`, referința `docs/api/layout.md`, cu tabelul generat din cod și păzit de un test). **Bara** (header) aparține direct ferestrei și nu are chenar; poate ține quick graph-urile în ea. O **pagină** (Performance, Apps, Services, Containers, paginile extensiilor) este ce alege navigarea; una singură este afișată. O pagină se compune din **panouri**, fiecare cu chenarul ei fin: panoul principal, selectorul de hardware, proprietățile (încorporate în pagina care le deține; deasupra mijlocului până sunt atașate la o parte), panoul de grafice (zonă sus și zonă jos) și panourile pe care le adaugă extensiile, atașate stânga sau dreapta (`overlay` este refuzat pentru ele). Spațiul dintre panouri este `panel_gap`, 0–24, strâns la maxim când vine dintr-un fișier. Panoul de grafice este un panou al paginii și niciodată o fereastră. **Ferestrele atașate** (`heresia_api::layout::{Side, Attached}`) sunt ferestre cu mărimea lor, lipite de o parte a ferestrei între bare și alunecând de-a lungul ei; ele nu fac parte din pagină. **Widgeturile** de grafice (`performance.widgets`, cel mult 8) sunt prima folosire: un tile lăsat peste pagină devine widget atașat (`graph_widget_attached`), unul dus în afara ferestrei devine o fereastră a lui peste celelalte (`graph-widget`, `graph_widget_places`); un grafic tras din widget e altul, iar un widget lăsat peste altul intră în stiva aceluia. Panourile existente (selectorul de hardware, proprietățile) își păstrează logica proprie: semantica nouă le descrie, nu le rescrie.

## Reguli pentru agnosticismul față de pluginuri

- Core-ul și interfața nu menționează niciun plugin. Un plugin este identificat printr-un ID atribuit de gazdă, niciodată printr-un câmp din manifest tratat special.
- Orice adaugă un plugin (pagini, acțiuni, setări, coloane, carduri, permisiuni acordate) este declarat ca date în manifest sau afișat generic.
- Comunicarea dintre pluginuri și cu gazda trece prin magistrala de servicii: importuri și exporturi versionate, metode și evenimente explicite, permisiuni acordate de utilizator. Serviciile gazdei sunt un furnizor rezervat, `heresia`, pe aceeași magistrală; niciun plugin nu poate folosi acest ID.
- Agnosticismul este o proprietate de la un capăt la altul: manifest, gazdă, interfață, adaptoare și consumator. Un API care doar pare generic, dar nu are niciun consumator real, nu implementează o capabilitate.
- Nu introduce în codul comun nume de furnizori, endpointuri, chei de setări sau comportamente ale unui plugin. Politica unui furnizor (cache, buget de cereri, limite de rată, texte) aparține pluginului.
- Reutilizează implementarea existentă înainte de a adăuga un utilitar, un trait sau un registru. Componentele comune ale interfeței (câmpuri de text, comutatoare, butoane) au o singură implementare; semantica normal/secret vine din date, nu din componente duplicate.
- Păstrează semantica de securitate a fiecărei capabilități în toate straturile. Un secret (`secret = true`) stă în depozitul de credențiale al sistemului, nu ajunge niciodată în procesul pluginului, în jurnale, diagnostice, argumente sau clipboard; pluginul îl primește doar ca boolean „setat/nesetat” și îl poate folosi numai prin legarea `{"secret": cheie}` într-o cerere `http` către o origine declarată.
- **Izolare dură (HARD GUARD):** un plugin nu poate opri, bloca, încetini sau deconecta aplicația. Datele venite de la un plugin sunt nesigure: validate la graniță și refuzate explicit, fără `panic`, `unwrap`/`expect` pe ele, fără bucle sau așteptări nelimitate pe firul principal. Un plugin care eșuează este oprit izolat, cu un mesaj fix pentru utilizator.
- **Limitare profesională:** fiecare serviciu al gazdei are limite de dimensiune, număr, rată și concurență. Peste limită, cererea este refuzată cu un text fix care nu dezvăluie dacă resursa există.

### HARD RULE: pluginurile sunt opționale, gazda este agnostică

- **Aplicația pornește fără niciun plugin instalat.** Existența unui plugin în `plugins/` nu îl transformă într-o funcționalitate implicită.
- **Este interzisă hardcodarea unui plugin în aplicație.** Numele, ID-urile, cheile setărilor, paginile și comportamentele unui plugin nu apar în core, gazdă, interfață sau adaptoare. Fixturile de test din `tests/` pot folosi ID-uri sintetice.
- **Orice implementare comună de care are nevoie un plugin este o capabilitate API agnostică, reutilizabilă de orice plugin**, acordată de utilizator în revizuirea nativă a permisiunilor. Nicio capabilitate nu poartă numele unui plugin.
- **Verificarea urmărește ambele situații:** fără plugin, aplicația rămâne completă, fără intrări UI reziduale; cu pluginul instalat, contribuțiile lui funcționează prin aceleași contracte generice.

### HARD RULE: pluginurile sunt programe, Heresia le găzduiește

- **Un plugin își face singur toată munca, în procesul lui:** stare, cache, buget, prezentare. Gazda face doar ce un guest WASM nu poate face fizic (socket de rețea, citirea fișierelor, stocare durabilă), cu limite, fără să calculeze semantica pluginului.
- **Formatul pluginului:** WASM este alegerea recomandată și izolată. O bibliotecă nativă sau un executabil sunt posibile, dar nu au izolarea interpretorului și rulează cu drepturile utilizatorului.
- **Licență și notice obligatorii:** orice pachet are `LICENSE` și `NOTICE`; instalatorul afișează avertismentul pentru pachetele din afara unui magazin, apoi licența și notice-ul, și nu instalează fără acceptarea explicită. Nicio cale (fereastră, linie de comandă) nu ocolește acest flux, iar instalarea nu acordă permisiuni.
- **Fiecare pagină a unui plugin are opțiunea ei nativă, oprită implicit.** O pagină se publică doar după ce utilizatorul o activează în Settings; guestul, `set`, `call` sau linia de comandă nu o pot activa.
- **Fără compatibilitate cu versiuni anterioare cât timp proiectul este în dezvoltare:** nu se adaugă căi de rezervă, aliasuri sau migrații pentru versiuni vechi.

## Interfața utilizatorului

- Motor: **Xen** (Apache-2.0, https://github.com/axxa-dev/Xen), de pe crates.io, cu toate crate-urile `xen*` fixate la aceeași versiune exactă (acum `=0.1.0-dev.5`) în `Cargo.toml` din rădăcină; o versiune nouă se adoptă deliberat, împreună cu codul care o folosește. Xen are propriile gazde de fereastră (Wayland, X11, Windows, macOS), rendererele Vulkan, OpenGL, Metal și Software, fără Freya, Skia sau winit și fără `[patch]` pe crate-urile lui.
- Fereastra își desenează singură bara de titlu, navigarea și butoanele (`WindowOptions::decorations(false)`); paleta vine din `window/paint.rs`, iar controalele `xen-kit` primesc tema din `window/ui.rs`. Panoul de notificări este o fereastră Xen `WindowKind::Popup` (X11 override-redirect).
- Platforme desktop: Linux (Wayland și X11), Windows și macOS. Punctele verificate și limitele fiecărei platforme sunt în `docs/qa-strategy.md` și în jurnalul de inginerie.

## Validare

- Înainte de a afirma că un comportament funcționează, rulează punctul real de intrare. Un test unitar trecut nu este acceptare vizuală sau end-to-end; o compilare reușită nu înseamnă rulare reușită.
- Interfața se verifică în aplicația reală (`scripts/runtime-smoke.py`, `scripts/ui-driver.py`, `scripts/api-probe-ui.py` rulează într-un compositor privat cu un profil de unică folosință). Profilul real al proprietarului nu se folosește pentru teste.
- Alege testele după comportamentul modificat și riscul de eșec. Nu înlocui testele comportamentale cu verificări ale șirurilor din sursă sau cu aserțiuni că o valoare nu este goală.
- Pentru o eroare, verifică traseul original care eșua, apoi același traseu după corecție.
- Profilarea se face la cerere sau la schimbări majore, comparând același profil de build și aceleași condiții (`cargo xtask bench`, `scripts/desktop-benchmark.py`).
- Precizează exact nivelul de verificare atins: compilat, testat, instalat, verificat prin sumă de control, comportament observat sau blocat.

## Fluxul Git

- **Autorizare:** commit, push, ramuri noi, merge, înlocuirea lui `main`, ștergerea ramurilor și publicarea se fac doar la cererea explicită a proprietarului.
- **Snapshot atomic în dezvoltare:** `main` are un singur commit-rădăcină semnat, cu întregul arbore. La publicarea autorizată, vechiul vârf devine `backup/main-<sha7>` în același `push --atomic`, cu lease exact pe fiecare referință. O coliziune de nume sau o mutare concurentă oprește publicarea.
- **Retenție:** rămâne un singur backup. Numai la autorizare, în aceeași operație, se elimină backupurile mai vechi de forma `backup/main-<sha7>` sau `main-<sha7>`, fiecare cu lease exact. Se verifică pe remote noul vârf, backupul și absența celor retrase. Nu se rescriu celelalte ramuri.
- **Extensiile nu ajung pe `main`.** Sursa lor urmărită va sta pe ramura `extensions`, sub `extension/<nume>/`; fiecare trimitere este o ramură `submission/<id>-<dată>` cu PR către `extensions`. `plugins/` rămâne copia locală, ignorată de git. Ramurile se creează doar când proprietarul o cere.
- Etichetele și release-urile le produce CI-ul, nu o mașină de lucru.

## Notă

- **AGENTS.md** se actualizează doar când se schimbă arhitectura sau când contextul devine depășit.
- **docs/** se actualizează strict cât este necesar ca documentația să reflecte codul.
- **.github/** se actualizează doar când este necesar sau la cerere; regiunile generate (`CHANGELOG.md`) se scriu doar cu `scripts/gen-docs.py`.
- **CI-ul GitHub** nu se modifică pentru a ocoli o regulă de arhitectură, cu excepția remedierii unei probleme existente.

## Starea dependențelor

Dependency state (2026-12-20): every crate is at the newest release Cargo can select; `cargo update --dry-run --verbose` reports nothing behind and `./check.sh audit` passes. The window is drawn with Xen, so Freya, Skia, winit, AccessKit/AT-SPI and `mundy` are no longer in the lockfile, nor their copies under `vendor/`. zbus 5 is not in the lockfile either: the Linux keyring store is a local port to `secret-service` 6 under `vendor/` with a `PATCHES.md`; drop it when its upstream publishes a release on zbus 6. `sysinfo` and `wasmi` stay pinned to an exact version on purpose: raise the pin together with the code that reads them.
