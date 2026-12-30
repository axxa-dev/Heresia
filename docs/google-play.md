# Heresia on Google Play

For the Android app `ro.heresia`. Policy pages checked on 2026-12-29. Quoted form answers below are proposed copy for the owner, not statements of approval. Check them against the signed bundle, its merged manifest and the forms Play shows for it. Verify both **Running** and **Installed** on the release candidate, not just an earlier screenshot of Running.

## First submission, in order

These are the owner's decisions and Console steps. Neither workflow makes them for you.

1. Open the existing app. **Before uploading any bundle, even a draft**, open **Play app signing → Change key** and choose to supply your own app signing key from a Java keystore. This is Heresia's release rule; do not accept the generated key by accident. Get the PEPK tool and encryption public key from this app's Console, follow the command it gives locally, enter passwords at the prompts, and upload the encrypted export. Register the upload certificate for the CI signer. Compare both certificate fingerprints with the intended ones. Google signs what is installed; the upload key authenticates what CI sends. Never send the raw keystore to Play or put the app signing key in CI. [Play App Signing](https://support.google.com/googleplay/android-developer/answer/9842756?hl=en)
2. Complete the app details: free **App → Tools**, support contact, countries, English listing, icon, feature graphic and screenshots from [the listing folder](../fastlane/metadata/android/en-US/). Put the two core functions below in the description and show them in screenshots. Enter the live public URL of [the privacy policy](../site/src/privacy.html), not a repository path. Verify it works without sign-in or geographical restrictions, names Heresia, gives a contact and explains access, disclosure, retention and deletion. Check for the policy text or a link **inside the app** as well; the Console URL alone is insufficient. [App setup](https://support.google.com/googleplay/android-developer/answer/9859152?hl=en) · [Categories](https://support.google.com/googleplay/android-developer/answer/9859673?hl=en) · [User Data](https://support.google.com/googleplay/android-developer/answer/10144311?hl=en)
3. Resolve the [data disclosures](#data-safety) and [support link](#voluntary-support) below. Install the candidate on a clean test device, check reviewer access and record the demonstrations. Use test apps and hide pairing codes, notifications unrelated to Heresia and personal data. [Prepare for review](https://support.google.com/googleplay/android-developer/answer/9859455?hl=en)
4. Create an **Internal testing** release in Play Console. Upload the signed AAB once, save a draft, check Play's permission list, complete **App content** and the declarations below, attach the real video links, add testers and a feedback channel, and review the release notes. Complete the first rollout and send changes for review when prompted. Use the web UI for the first restricted-permission submission: Google warns that API rollout before permission approval fails. If an API draft already exists, inspect it and reuse the bundle; do not upload another file with that version code. [Permission review and API instructions](https://support.google.com/googleplay/android-developer/answer/9214102?hl=en) · [Rollout](https://support.google.com/googleplay/android-developer/answer/7159011?hl=en)
5. For subsequent automated testing releases, enable the Google Play Developer API and invite the dedicated service account under **Users and permissions**. Limit access to this app and the read and testing-release operations it needs, not production. Configure the publication environment separately. [API setup](https://developers.google.com/android-publisher/getting_started)
6. Run the [closed test](#closed-testing-and-production) if required. The owner applies for production access, chooses the countries and production release, reviews all changes and explicitly publishes. No workflow promotes to production.

### What the workflows send

- [Release build](../.github/workflows/release.yml) on main: choose a channel and a new build number, tick **Google Play bundle**. `cargo xtask android --play` builds the release AAB. [Gradle](../android/app/build.gradle) uses the build number as `versionCode` across channels. The job signs with the upload alias `upload` using `PLAY_UPLOAD_KEYSTORE` (base64 PKCS12) and `PLAY_UPLOAD_KEYSTORE_PASSWORD`, checks the signer and keeps `heresia-<version>-<channel>.<build>-play.aab` in `play-bundle` for 14 days. It sends nothing to Play.
- [Release deployment](../.github/workflows/release-deploy.yml): select the same channel and number. It pins the artifact ID from the newest matching build run. GitHub publication is separate. **none** (default) does nothing on Play; **draft** stages the release on internal testing without distributing it; **internal** requests a completed internal release for testers. Until the first release has been sent manually, use only a draft if using the API at all.
- [The uploader](../scripts/play-upload.py) uses `PLAY_SERVICE_ACCOUNT_JSON` from `application-release-publication`. It sends the signed bundle if needed, release name, version code and status, then reads back the track. It can complete the same draft without re-uploading. A different bundle needs a new build number. If commit or read-back fails, check Play Console before retrying. It does **not** upload listing text, images, declarations, videos, tester lists or release notes.

## Package visibility

**Declare `QUERY_ALL_PACKAGES`.** Google treats installed-app inventory as sensitive. Select the matching device/app search use case if offered. Do not select antivirus or file manager. Searching all installed apps must be a core, prominently advertised feature; a process monitor alone is not an automatic exception. Approval is Google's decision. [Broad package visibility](https://support.google.com/googleplay/android-developer/answer/10158779?hl=en) · [Permissions policy](https://support.google.com/googleplay/android-developer/answer/16558241?hl=en)

**Store presence → Main store listing → English (United States):** paste [the title](../fastlane/metadata/android/en-US/title.txt), [short description](../fastlane/metadata/android/en-US/short_description.txt) and [full description](../fastlane/metadata/android/en-US/full_description.txt) into their matching fields. Upload [the icon](../fastlane/metadata/android/en-US/images/icon.png), [feature graphic](../fastlane/metadata/android/en-US/images/featureGraphic.png) and [phone screenshots](../fastlane/metadata/android/en-US/images/phoneScreenshots/) in numeric order. Include the Installed search in the permission demonstration. [Store listing setup](https://support.google.com/googleplay/android-developer/answer/9859152?hl=en)

**First internal release notes (English):**

> Search installed apps, see which processes are running and follow processor and memory use on your home screen. Start Shizuku or Athena and allow Heresia to see other running apps and manage packages.

**Core functionality and why narrower queries will not work:**

> Heresia is a process and app manager. Apps → Installed searches all apps Android makes visible, including disabled apps and apps without launcher icons. Running matches processes with their app names and icons. We cannot predict which packages you have. A fixed package list or launcher query would miss apps and leave processes unidentified. We use this inventory on the device, not for advertising, analytics or sale. Heresia does not install APKs.

**Review instructions and permission video:**

> Follow the Shizuku instructions under App access. Open Apps → Running, expand an app and show its processes. Switch to Installed, search for the same app by name or package, then find an app that is not running. Show its details and return without changing it.

Provide a reviewer-accessible YouTube link or supported video file link. If access would be unexpected, disclose what is accessed, why and with whom it is shared **in the app before access**, and get affirmative consent. A store description or a system permission prompt is not a substitute. [Declaration form and video](https://support.google.com/googleplay/android-developer/answer/9214102?hl=en) · [Prominent disclosure](https://support.google.com/googleplay/android-developer/answer/10144311?hl=en)

[Installed.java](../android/app/src/main/java/ro/heresia/Installed.java) queries packages and accessible profile activities. [HeresiaActivity](../android/app/src/main/java/ro/heresia/HeresiaActivity.java) resolves process labels; [Installed search](../crates/heresia-ui/src/app/installed.rs) matches names and packages. [Package actions](../crates/heresia-core/src/installed/android.rs) include saving a local copy, disabling and uninstalling; none installs an APK. **Do not request `REQUEST_INSTALL_PACKAGES`** or declare an installer. Check that the merged manifest still omits it. [Install permission](https://support.google.com/googleplay/android-developer/answer/16558241?hl=en)

**If asked about management actions:**

> With Shizuku or Athena authorization, Heresia asks you to confirm the exact application before uninstalling or disabling it, and asks before it has Android clear the caches of all applications at once. Save APK starts immediately when selected. It copies package files, not private app data, to Downloads/Heresia as .apk or, for split packages, .apks. Delete those copies separately in a file manager.

## Foreground service

Declare **`FOREGROUND_SERVICE_SPECIAL_USE` → specialUse → Other** if there is no exact preset. The [manifest](../android/app/src/main/AndroidManifest.xml) has the base permission, typed service and subtype explanation. Live system graphs do not transfer files or track health or location. Google reviews special use individually. [Android special use](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use) · [Play criteria](https://support.google.com/googleplay/android-developer/answer/16559646?hl=en) · [Declaration fields](https://support.google.com/googleplay/android-developer/answer/13392821?hl=en)

**Use case:**

> Live processor and memory graphs for a home-screen widget the user adds.

**Function:**

> Adding the Heresia widget starts GraphService. While the screen is on it samples memory and available processor usage about every two seconds and redraws the widget, even when Heresia's window is closed. The service posts an ongoing notification. Sampling pauses with the screen off and resumes when it turns on. Removing the last widget stops the service. After a restart Heresia tries to resume only if a widget remains.

**If deferred:**

> The widget would show no current measurements when the user adds it or wakes the phone. Scheduled widget updates cannot provide a live graph at two-second intervals.

**If interrupted:**

> The graph would freeze or miss short spikes while the user is watching. Later samples cannot recover that missing history.

**Video link:** paste a real link, accessible without requesting permission. Record this sequence on the submitted build:

1. Start with no Heresia widget. With the sampling helper authorized, open Apps → **App actions** (⋮) → **Put graphs on the home screen**. Confirm in the launcher. If pinning is unavailable, long-press Home → Widgets → Heresia and place it.
2. Return Home and film several graph changes with the app window in the background. Show the ongoing **Graphs on the home screen** notification where visible, or Android's **Active apps** entry. The manifest does not request `POST_NOTIFICATIONS`; on Android 13+ the drawer may not show it. [Android notification behavior](https://developer.android.com/develop/ui/views/notifications/notification-permission)
3. Turn the screen off, wake it, show updates resuming, tap the widget to open Heresia, then return Home. Use a second camera if screen recording stops on lock.
4. Remove the last widget. Show the service entry disappearing. Do not present screen-off as service shutdown: only sampling pauses.

[Widget and boot receiver](../android/app/src/main/java/ro/heresia/GraphWidget.java) · [Service and notification](../android/app/src/main/java/ro/heresia/GraphService.java) · [Menu](../crates/heresia-ui/src/window/workspace_menu.rs) · [Android's 30-minute widget update minimum](https://developer.android.com/develop/ui/views/appwidgets/advanced). The service can stay alive with the screen off and samples with the screen on even behind other apps. Explain this honestly: necessity and duration are review risks.

## Other manifest permissions

These are normal Android permissions. No separate Play declaration for these three was identified in the [permissions policy](https://support.google.com/googleplay/android-developer/answer/16558241?hl=en). Check the [alerts for the uploaded bundle](https://support.google.com/googleplay/android-developer/answer/9214102?hl=en). If asked, use these explanations:

- [ACCESS_HIDDEN_PROFILES](https://developer.android.com/reference/android/Manifest.permission#ACCESS_HIDDEN_PROFILES): “Heresia uses Android's profile APIs to label apps and processes in profiles Android makes available. It does not unlock a private space.” [Profiles.java](../android/app/src/main/java/ro/heresia/Profiles.java) handles unavailable profiles. Android documents a default-home role **as well as** the permission for launcher visibility. Heresia is not a home launcher. Do not promise private-space visibility; confirm a real need or remove the permission before release. [Android private space](https://developer.android.com/about/versions/15/behavior-changes-all#private-space)
- [RECEIVE_BOOT_COMPLETED](https://developer.android.com/reference/android/Manifest.permission#RECEIVE_BOOT_COMPLETED): “After restart, GraphWidget checks whether a Heresia widget is still on the home screen. Only then does it try to resume its live graphs.” If Android refuses a background start, opening Heresia retries. This belongs in the foreground-service explanation above.
- [INTERNET](https://developer.android.com/reference/android/Manifest.permission#INTERNET): “Heresia can fetch translations from GitHub and, when configured, the extension catalogue. Optional extensions need a separate grant to contact their declared HTTPS destinations.” Network use must still be assessed for [Data safety](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en).

## Data safety

Apps exclusively in internal testing are exempt from the Data safety form. Complete it before closed testing. It covers the released app and third-party code, not just data received by the developer. Local processing alone is not collection; transfers to another app on the device can still be sharing. A specific, expected user-directed transfer can be exempt from **sharing**, not automatically from **collection**. Even ephemeral off-device processing must be reported. [Google's definitions, exceptions, data types and form](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en)

### What leaves the device

- **Process and app data.** The [Android bridge](../crates/heresia-android/src/application.rs) and [sampling helper](../crates/heresia-core/src/helper.rs) use local calls and pipes, not a reporting server. [Rights.java](../android/app/src/main/java/ro/heresia/Rights.java) asks Athena or Shizuku to start Heresia's own packaged sampler. A package saved to Downloads is a local copy. No inventory, usage history, graphs, search terms or diagnostic reports are attached to the built-in GitHub requests.
- **Translations.** [Language selection and refresh](../crates/heresia-app/src/languages.rs) default to the device language. English is built in. Other languages can trigger an automatic lookup, a download when needed and daily checks; a manual refresh is also possible. The [fetch helper](../crates/heresia-store-fetch/src/lib.rs) makes HTTPS GET requests to GitHub for a versioned language list and a file named by language tag. This reveals the requested resource, app version and sometimes a language or region tag. It is not a GPS fix or a unique device identifier.
- **Catalogue.** The [catalogue client](../crates/heresia-app/src/store_branch.rs) uses GitHub's extensions branch, manifests and release assets. **This checkout has no store verification key**: [trust.rs](../crates/heresia-app/src/store/trust.rs) sets `STORE_PUBLIC_KEY` to `None`. [Setup](../crates/heresia-app/src/store/worker.rs) fails and [the UI](../crates/heresia-ui/src/app/distribution.rs) does not schedule catalogue refresh. Do not describe catalogue traffic as unconditional. This does not disable translation downloads.
- **Diagnostics.** [Crash capture defaults to off](../crates/heresia-app/src/config.rs), and [the external minidump recorder](../crates/heresia-app/src/diagnostics/crash_watch.rs) is Linux-only. Separately, [Android startup](../crates/heresia-ui/src/lib.rs) installs [local panic and hang reporting](../crates/heresia-app/src/diagnostics/incident.rs). These files stay in the profile; there is no automatic upload. Do not say that diagnostics are never written.
- **Optional extensions.** None ships enabled. [Network requests](../crates/heresia-plugins/src/host/http.rs) require a [grant](../crates/heresia-api/src/service_bus.rs) and a declared HTTPS origin. A guest can send a request body. [The broker](../crates/heresia-plugins/src/host/broker.rs) also checks permission and one-use authorization for an executable upload. An origin restriction does not tell you what the body contains. Review any offered extension's actual transfers and recipients; consent alone does not remove every disclosure obligation. [Third-party code and sensitive data](https://support.google.com/googleplay/android-developer/answer/10144311?hl=en)

### Form answers

**Do not certify “No data collected” solely from a source review.** GitHub necessarily sees the connection address. Its [privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) describes request logs and general location inferred from IP. Google's [IP address FAQ](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en) says to classify by actual use, including location inference. This code does not perform that inference. Confirm the treatment of these public download requests and any extension data before submitting. The following is the worksheet for the built-in app without reportable third-party processing:

| Question | Answer to enter |
| --- | --- |
| Does your app collect or share any of the required user data types? | **No** only if the checks above establish no reportable use. Otherwise **Yes** and complete the affected rows below. Keep the form in draft if unresolved. |
| Account creation methods | **My app does not allow users to create an account.** No Heresia sign-in, social login or external Heresia account creation. Shizuku authorization is not an account. |
| Account deletion | **Not applicable**; no account deletion URL. Complete any deletion questions Play displays. |
| User data deletion requests | **No** if shown: no developer-operated remote deletion mechanism. Clearing app storage removes local app state, not exported copies or another provider's logs. Do not claim automatic deletion within 90 days. |
| All collected data encrypted in transit? | Skipped on the No branch. **Yes** for the verified HTTPS fetch and broker paths if these are the only reportable paths. Recheck all included code before answering Yes globally. |
| Data types | **None** on the No branch. No built-in reporting of App activity → Installed apps, App interactions, In-app search history; App info and performance → Crash logs, Diagnostics, Other performance data; or Files and docs. No built-in advertising ID, contact, payment, health, message, media or browsing-history collection. |
| Usage and handling | Skipped on the No branch. Do not invent purposes for locally processed data. |
| Independent security review or other optional badges | **No** unless the owner has the qualifying review or certification. |
| Preview | Compare the label against the actual candidate, third-party practices and public privacy policy before submitting. |

[Form flow and security questions](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en) · [Account and data deletion](https://support.google.com/googleplay/android-developer/answer/13327111?hl=en)

**If the answer is Yes:** for confirmed IP geolocation, select **Location → Approximate location**, not precise location. For identification of an individual device, select **Device or other IDs**. For an extension transmitting an inventory or a file, assess **Installed apps** or **Files and docs**, plus the actual contents. For each affected type mark **Collected** for transmission off device and **Shared** for a third-party transfer unless a documented exception applies. Do not assume GitHub acts solely on the developer's instructions. Select **not ephemeral** for retained logs; **optional** only where everyone can decline before collection (an automatic fetch is not itself an opt-in). Select **App functionality** for delivering requested features and any other actual purposes, such as **Analytics**, only with evidence. [Data types, purposes and sharing exceptions](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en)

## App access and content

**App access:** choose **All or some functionality is restricted** to supply the setup instructions. No Heresia username, password, payment or region restriction. The running-process list is limited to Heresia without a helper; package listing uses Android APIs separately. If the form changes, supply these steps in the permission review instructions too. [Review access](https://support.google.com/googleplay/android-developer/answer/15748846?hl=en) · [Console requirements](https://support.google.com/googleplay/android-developer/answer/10788890?hl=en)

**Instruction name:** Heresia — other running apps with Shizuku

**Instructions:**

> No login or root. Android 11+, Wi-Fi: install Shizuku from Google Play. Tap Build number 7 times. In Developer options enable USB and Wireless debugging. In Shizuku allow notifications and tap Pairing. In Wireless debugging tap Pair device with pairing code. Enter the code in Shizuku's notification. In Shizuku tap Start. Open Heresia and allow Shizuku access (Try again or Allow if needed). Compare Apps → Running and Installed. Without access Running shows only Heresia.

[Shizuku on Google Play](https://play.google.com/store/apps/details?id=moe.shizuku.privileged.api) · [Shizuku setup](https://shizuku.rikka.app/guide/setup/) · [Developer options](https://developer.android.com/studio/debug/dev-options) · [Heresia prompts](../crates/heresia-ui/src/window/phone.rs). Restart Shizuku after reboot. Athena is an alternative, not a second requirement. Use a dedicated test device, revoke access and turn debugging back off afterwards. Never submit the pairing code. Check access from a clean install; a video does not replace it.

- **Ads:** **No, my app does not contain ads.** No ad placements or ad SDK identified. The voluntary support link is assessed separately below. [Ads declaration](https://support.google.com/googleplay/android-developer/answer/9859455?hl=en)
- **Target audience:** proposed **18 and over** only if the owner intends adult users managing their own devices. Not designed for children. This is a product decision, not an IARC rating and not a requirement to block minors. Declare any other intended age groups honestly. [Target audience](https://support.google.com/googleplay/android-developer/answer/9867159?hl=en)
- **Content ratings:** enter the owner's monitored IARC email. Choose **All other app types** (utility, not a game, social or communication app). For the built-in experience answer **No** to violence, sexual material, profanity, controlled substances, gambling, paid digital goods, user-to-user communication, location sharing and unrestricted web browsing. External browser links do not make Heresia a browser. If asked whether content can be obtained after installation, **Yes** for translations and optional extensions; distinguish this from a public user-content feed. Reassess the actual catalogue and any guest content. Accept the ratings assigned, not a guessed age label. [IARC process](https://support.google.com/googleplay/android-developer/answer/9859655?hl=en)
- **Other declarations:** “My app doesn’t provide any health features” and “My app doesn’t provide any financial features.” The graphs monitor hardware, not people. Heresia is not a news or government app. [Health form](https://support.google.com/googleplay/android-developer/answer/14738291?hl=en) · [Financial form](https://support.google.com/googleplay/android-developer/answer/13849271?hl=en) · [Review checklist](https://support.google.com/googleplay/android-developer/answer/9859455?hl=en)

## Voluntary support

**Decision of the owner: the Ko-fi button stays, as in Peersus.** The edition for Google Play is the same as everywhere else. [Settings → About](../crates/heresia-ui/src/window/settings_view/about/support.rs) opens an external page only on a press, offers no entitlement, reward or priority, and says that it is voluntary. What Google writes about it is quoted below, for a reviewer who asks.

[Payments, sections 3 and 4](https://support.google.com/googleplay/android-developer/answer/9858738?hl=en) excludes peer-to-peer payments from Play billing. It says:

> Other than the conditions described in Section 3, Section 8, and Section 9, apps may not lead users to a payment method other than Google Play's billing system.

Google explicitly includes buttons and links. Its [direct tips and contributions answer](https://support.google.com/googleplay/android-developer/answer/10281818?hl=en) says:

> In cases where 100% of the tip or contribution from a user goes to the creator and the payment does not grant access to any digital content or services (including stickers, badges, special emojis etc.), then we regard this as a peer-to-peer payment and use of Google Play’s billing system is not required. If any of these things is not true, then Google Play’s billing system must be used in accordance with the policy requirements.

A genuine direct tip can qualify. [Ko-fi's fees](https://help.ko-fi.com/hc/en-us/articles/360002506494-What-are-the-fees-on-Ko-fi) depend on the mode and payment type; processors also charge fees. The FAQ does not explain how processor deductions count toward 100%. The code cannot establish the account's fees or whether the destination offers memberships or rewards. Do not claim the exception without checking the actual flow and resolving that ambiguity with Play. No tax-exempt charity claim or regional external-payment program is assumed.

## Extensions and downloaded code

[Device and Network Abuse](https://support.google.com/googleplay/android-developer/answer/16559646?hl=en) bars self-updates outside Play and downloading executable code such as DEX, JAR or native libraries. It excepts code run by a VM or interpreter providing indirect Android API access. Runtime-loaded interpreted code must still not enable policy violations. **This is not blanket approval of WASM or of a third-party catalogue.**

**If asked how extensions run:**

> Heresia does not update itself outside Google Play. No extension is bundled. On Android only WebAssembly guests run, in a packaged interpreter with a limited message interface. Extensions do not call Android APIs directly. The host checks granted capabilities and restricts network requests to declared HTTPS destinations. Heresia does not load downloaded native libraries, DEX or JAR extensions.

[Android packaging](../xtask/src/android.rs) includes the WASM and WASM canvas workers, not the native guest host. [The interpreter](../crates/heresia-plugin-runtime/src/wasm.rs) limits memory and work; [native and executable guest launch](../crates/heresia-plugins/src/service.rs) refuses non-Linux targets. [The self-updater](../crates/heresia-app/src/update_install.rs) is unavailable on Android. Review local packages as well as store packages. Do not let a guest bypass permissions, direct the shell helper, collect an undisclosed inventory or interfere with another app. Explain user authorization for the sampler and each management action: the same policy also prohibits unauthorized interference and sandbox circumvention to derive activity or identity.

## Closed testing and production

For **personal developer accounts created after November 13, 2023**, run a **closed** test with at least **12 testers continuously opted in for the preceding 14 days** when applying. Internal testing alone never satisfies this. An internal tester must opt out of internal and opt into closed; an interruption restarts that tester's count. Use a margin above 12, distribute the closed opt-in link, exercise real workflows and record feedback. [Testing requirement](https://support.google.com/googleplay/android-developer/answer/14151465?hl=en) · [Track eligibility](https://support.google.com/googleplay/android-developer/answer/9845334?hl=en)

On **Dashboard → Apply for production**, report actual recruitment difficulty, participation, differences from expected use, how feedback was gathered and what it said. Supply an honest first-year install estimate, the changes made and the evidence of readiness. Do not invent these answers or assume access is automatic. [Production application questions](https://support.google.com/googleplay/android-developer/answer/14151465?hl=en)

**Intended users:**

> People who want to identify running processes, inspect installed applications and understand processor and memory use on their own Android devices.

**Value:**

> Heresia connects a running process to its application, shows installed apps even when they are not running, and lets people follow live resource use in the app or on the home screen. Measurements unavailable on a device are not reported as zero.
