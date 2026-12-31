# Contractul Heresia

Heresia arată ce rulează pe un calculator și lasă omul să lucreze cu el: procese, servicii, containere, măsurători și istoria lor. Acest fișier este forma scurtă, pentru cine schimbă codul. Forma întreagă este în [`docs/architecture.md`](docs/architecture.md), pașii de lucru în [`docs/development.md`](docs/development.md), restul în [`docs/`](docs/README.md).

## Identitate

- **Privește, nu schimbă.** Fără cerere, Heresia numai citește. O comandă asupra unui proces, serviciu sau container cere confirmarea țintei exacte. Aplicația nu ridică drepturi, nu trimite telemetrie și nu încarcă nimic de la sine.
- **Ownerul lucrează, fereastra arată.** Procesul `heresia` eșantionează, execută, ține profilul și pluginurile; `heresia-ui` desenează ce primește. Fără owner nu există o cale de rezervă în fereastră. Ownerul se închide cu fereastra, dacă omul nu a cerut să rămână.
- **Ce nu s-a citit se spune nemăsurat**, niciodată zero sau o valoare veche. Un proces este PID împreună cu momentul pornirii.
- **Costul urmează ce se vede:** detaliul unui proces se citește numai pentru rândurile de pe ecran sau pentru o coloană care îl cere.
- **Fără niciun plugin, aplicația este întreagă.** Niciunul nu vine cu ea.
- **Numai engleza este în aplicație.** Orice altă limbă este un fișier de pe ramura `languages`, luat de pe GitHub după limba dispozitivului, la pornire, sau adăugat de om. Ce citește omul se scrie `t!("…")` în fereastră și `title!("…")` în restul, arătat cu `tr(…)`; vezi [`docs/development.md`](docs/development.md#languages).

## Părți

| Parte | Ține | Nu ajunge la |
|---|---|---|
| `heresia-core` | Citirea sistemului, istoria, containerele, ecranul ca țintă pentru o fereastră | O interfață, un plugin |
| `heresia-api` | Contractul pluginurilor și SDK-urile de guest; numai de el depinde o extensie | Gazda |
| `heresia-plugins` | Gazda: workeri, drepturi verificate la fiecare operație, servicii generice | Nucleul, interfața |
| `heresia-plugin-runtime`, `heresia-render` | În procesul pluginului: interpretorul WASM cu limite, încărcătorul nativ; desenul unui canvas în pixeli | Aplicația, o fereastră |
| `heresia-app` | Setările, linia de comandă, ownerul, aprobarea pachetelor, secretele, înregistrarea istoriei, programele ajutătoare ale pluginurilor | Un toolkit |
| `heresia-ui` | Fereastra. `src/app/` este starea și regulile, fără toolkit; `src/window/` desenează cu Xen. Același program este și panoul de notificări, și widgetul de grafice din afara ferestrei | Logica de business, conținutul unui plugin |
| `heresia-store-fetch` | Descărcările, într-un proces scurt; aplicația le verifică înainte să le folosească | Profilul |
| `heresia-diag` | Captura unui crash, oprită implicit, dintr-un proces separat | |
| `heresia-sampler`, `heresia-android` | Eșantionarea pe telefon cu drepturile shell; aplicația de Android | O regulă proprie |
| `xtask` | Verificarea și construirea | |
| `templates/hello-guest` | De aici pornește o extensie nouă | |
| `plugins/` | Copii de lucru ale extensiilor, ignorate de git. Aplicația nu le construiește și nu le livrează | |

## Fereastra

O fereastră este `window { bar, page { panel, … } }`; cuvintele sunt în `heresia_api::layout`, referința în [`docs/api/layout.md`](docs/api/layout.md). Bara este a ferestrei, pagina este ce alege navigarea, una odată, iar panourile sunt ale paginii. Ferestrele atașate stau în afara ei, de o parte, și nu acoperă niciodată o pagină. Un singur loc hotărăște unde ajunge un grafic tras: `crates/heresia-ui/src/window/carry.rs`.

## Reguli pentru pluginuri

- **Nici aplicația, nici API-ul nu numesc un plugin.** ID-ul îl dă gazda. Ce adaugă un plugin este declarat ca date și arătat generic; ce îi trebuie este o capabilitate folosibilă de oricare altul, verificată cu și fără el.
- **Un plugin își face singur munca,** în procesul lui: stare, cache, buget, texte. Gazda face numai ce un guest WASM nu poate: rețea, fișiere, stocare, cu limite și fără să înțeleagă ce cere.
- **Nu poate opri, bloca sau încetini aplicația.** Ce vine de la el este neîncrezut: verificat la graniță și refuzat cu un text fix, fără `panic`, `unwrap` sau așteptări fără limită. Fiecare serviciu are limite de mărime, număr, ritm și concurență.
- **Dreptul îl cere manifestul și îl dă omul,** iar gazda îl verifică la fiecare cerere, după ce a fost acordat, nu numai declarat.
- **Un secret nu intră în procesul pluginului.** El află numai dacă este setat și îl folosește printr-o legătură într-o cerere `http` spre o origine declarată.
- Instalarea trece numai prin instalatorul aplicației, cu textul citit și acceptat.

## Construire și încercare

- `./dev.sh` construiește și instalează pe calculatoarele proprietarului, `./build.sh desktop` numai construiește, `./check.sh [sarcină]` verifică; toate trec prin `cargo xtask`. Un instrument lipsă este `INCONCLUSIVE` și pică poarta. O instanță deschisă nu se repornește fără cerere.
- O versiune se recunoaște după commit și digestul artefactului; numărul ei nu crește de la sine.
- `CARGO_TARGET_DIR` nu se pune pe `/tmp`, care este în memorie.
- Interfața se încearcă în programul real, cu un profil de unică folosință; ce dovedește fiecare fel de test este în [`docs/qa-strategy.md`](docs/qa-strategy.md).
- O regulă de arhitectură nu se ocolește prin CI. Zonele generate se scriu cu `scripts/gen-docs.py`.

## Git

- `main` de pe server are un singur commit semnat, cu întregul arbore. La publicarea cerută, vechiul vârf devine `backup/main-<sha7>` în același `push --atomic`, cu lease exact pe fiecare referință; rămâne un singur backup, iar celelalte ramuri nu se rescriu. O mutare între timp oprește publicarea.
- Extensiile nu ajung pe `main`: sursa lor stă pe ramura `extensions`, iar o trimitere este o ramură `submission/<id>-<dată>` cu PR spre ea.
- Etichetele și lansările le face CI-ul.

<!-- common to all projects: changed in site-kit/agents/common.md, copied by kit.js -->
## În toate proiectele proprietarului

1. **Ce există este adevărul.** Unde fișierul acesta spune altceva decât codul, se corectează în aceeași schimbare. Versiunile, numerele și stările stau unde sunt ținute.
2. **Numai la cuvântul proprietarului** se face commit, push, lansare, deploy sau publicare, ori se schimbă alt proiect. Fiecare se cere separat.
3. **Agnostic.** Nucleul nu numește niciun plugin, furnizor sau produs. Ce îi trebuie unuia este o capabilitate pe care o poate folosi oricine. Ce ar putea vrea altfel un om este o setare cu o valoare implicită și cu un efect.
4. **Nimic nu se simulează.** Ce s-a cerut pe nume se dă, sau se refuză cu motivul; nu se înlocuiește pe tăcute. Ce nu poate merge undeva spune asta acolo.
5. **În repaus nu rulează nimic.** Lucrul pornește de la un eveniment sau un singur termen, nu din întrebări repetate.
6. **Numai cifre măsurate,** cu locul măsurării. Un buget se numește buget.
7. **Un secret rămâne unde este păstrat:** nu ajunge în jurnal, eroare, diagnostic, clipboard, argument sau test. Numele, adresa și mașina unui om real nu stau într-un depozit.
8. **Un program testat nu atinge ce este al omului:** fișiere, setări, chei, desktopul, programul care îi rulează. Scrie numai în `target/`, are un desktop izolat (`scripts/places`); pe telefon (NX) este alt pachet, în profilul de lucru al agenților, pe un ecran virtual, cu al lui stins. Herdr, în care rulează toți agenții, nu se oprește și nu se atinge, nici socketurile lui.
9. **Făcut o singură dată.** Ce îi trebuie unei interfețe se face în Xen, pentru toți: scrie ce vrea să facă un om, sau un test care pică, în `~/Projects/Xen/docs/todo/`. Nu se ocolește în altă parte. Pachetele Xen au aceeași versiune exactă și se mută împreună, după notele din `docs/user/migrations/`. Codul comun se schimbă în `~/Projects/site-kit`.
10. **O singură versiune a unei biblioteci.** Dependențele se declară o dată, în `Cargo.toml` din rădăcină. `cargo common` oprește un build mai vechi decât alt proiect; `cargo common update` îl aduce la zi. Ea nu se oprește.
11. **`unsafe`** stă numai în crate-uri mici, fiecare pentru o platformă, cu motivul la fiecare bloc.
12. **Scris în aceeași zi:** o regulă care leagă mai mult de un fișier, în `docs/decisions/NNNN-nume.md` (o schimbare împotriva uneia începe prin a o schimba pe ea, și numai proprietarul face una `Accepted`); ce s-a întâmplat, și ce n-a mers, în jurnal, ca `E-NNN`. `VERIFIED` înseamnă văzut prin intrarea reală. Un pas pe care îl vede un om îl închide proprietarul.
13. **Limba.** Codul și documentele sunt în engleză, fișierul acesta în română; `docs/todo/` și `docs/user/` pot fi și ele.
14. **Nu rămân gunoaie.** `/tmp` este RAM: plin, oprește calculatorul. Ce a făcut o probă șterge cine a făcut-o, în aceeași sesiune; la fel o copie din `.backup/`, odată schimbarea în git. Pe GitHub rămâne cel mult un `backup/main-<sha7>`.
<!-- /common -->
