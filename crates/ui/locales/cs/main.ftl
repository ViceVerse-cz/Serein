# cs application translations. Edit with Weblate or any Fluent editor.

language-system = Systém
language-group = Jazyk
language-label = Jazyk zobrazení
language-description = Zvolte jazyk aplikace Serein. Obsah Discordu se nepřekládá.
section-app = Nastavení aplikace
section-customization = Přizpůsobení
page-account = Můj účet
page-profile = Profil
page-general = Obecné
page-network = Síť
page-appearance = Vzhled
page-chat = Chat
page-messaging-permissions = Oprávnění zpráv
page-notifications = Oznámení
page-registered-games = Registrované hry
page-voice = Hlas a video
page-keybinds = Klávesové zkratky
page-storage = Data a soukromí
page-updates = Aktualizace
page-extensions = Rozšíření
page-themes = Motivy
description-account = Účet Discord přihlášený na tomto zařízení.
description-profile = Zvolte, jak se zobrazujete na Discordu.
description-general = Spouštění, okno a grafika na tomto zařízení.
description-network = Proxy a obcházení DPI pro vlastní připojení Sereinu v tomto zařízení.
description-appearance = Motiv, barvy, efekty okna a rozvržení.
description-chat = Chování zpráv, médií, odkazů a posouvání.
description-messaging-permissions = Určete, kdo vás může kontaktovat a jak se filtrují zprávy.
description-notifications = Zvolte, která oznámení dostáváte a jak se zobrazují.
description-registered-games = Sdílejte, co hrajete, a opravte nebo přidejte hry, které Serein rozpozná.
description-voice = Mikrofon, reproduktory, kamera a zpracování hlasu.
description-keybinds = Klávesové zkratky aplikace Serein.
description-storage = Co Serein uchovává na tomto zařízení.
description-updates = Udržujte Serein na tomto zařízení aktuální.
description-extensions = Správa komunitních pluginů.
description-themes = Výběr komunitního motivu.
theme-maker = Tvůrce motivů
search = Hledat
no-settings-found = Nebyla nalezena žádná nastavení
search-suggestion = Zkuste motiv, oznámení, hlas nebo mezipaměť.
exit-preview = Ukončit náhled
log-out = Odhlásit se
unofficial = Neoficiální · bez podpory Discordu
offline-preview = Offline náhled · změny zůstanou v této relaci a nikdy se neodešlou.
general-startup = Spouštění
general-open-at-startup = Otevřít Serein při spuštění počítače
general-open-at-startup-description = Serein se přihlásí a připojí na pozadí.
general-start-minimized = Spustit minimalizovaně
general-start-minimized-description = Spustí se na pozadí, aby vám nepřekážel.
general-startup-unavailable = Automatické spuštění je dostupné ve Windows a macOS.
general-window = Okno
general-hide-decorations = Bez záhlaví okna
general-hide-decorations-description = Pro dlaždicové správce oken: odebere všechna záhlaví a okraje včetně záhlaví Serein. K přesunu, změně velikosti nebo zavření použijte správce oken.
general-custom-title-bar = Vlastní záhlaví okna
general-custom-title-bar-description = Nahradí systémový titulní pruh záhlavím Serein ve stylu GTK 4.
general-hide-title-bar = Skrýt titulní pruh Sereinu
general-hide-title-bar-description = Místo něj použije systémový titulní pruh a tlačítka okna.
general-hide-title-bar-driver-required = Vyžadováno ve Windows s Intel OpenGL, aby obsah okna správně lícoval s jeho rámem.
general-keep-menu-bar = Ponechat Serein v řádku nabídek
general-keep-system-tray = Ponechat Serein v oznamovací oblasti
general-menu-bar-description = Zavřením okna zůstane Serein v řádku nabídek. Ukončíte ho z jeho nabídky.
general-linux-tray-description = Po zavření zůstane Serein spuštěný. Pomocí ikony ho zobrazíte, minimalizujete nebo ukončíte.
general-windows-tray-description = Zavřením okna zůstane Serein v oznamovací oblasti. Ukončíte ho z její nabídky.
general-tray-unavailable = Oznamovací oblast není na této platformě dostupná.
general-tray-host-lost = Hostitel oznamovací oblasti není dostupný. Ikona se vrátí po spuštění hostitele StatusNotifier.
general-graphics = Grafika
general-render-with = Vykreslovat pomocí
general-graphics-api = Grafické API
general-graphics-api-description = Projeví se po restartu Sereinu. Pokud vybrané API nedokáže vykreslit okno, použije se automatický výběr.
general-graphics-api-env-override = API pro toto spuštění určuje WGPU_BACKEND. Pro použití tohoto nastavení odeberte proměnnou prostředí.
general-gpu-restart = Projeví se při příštím spuštění Sereinu.
general-gpu-current-prefix = Aktuálně vykresluje
general-steady-refresh-rate = Stálá obnovovací frekvence
general-steady-refresh-rate-description = Dokud je Serein aktivním oknem, vykresluje na obnovovací frekvenci displeje, takže monitory s proměnlivou obnovovací frekvencí (VRR, G-SYNC, FreeSync) mohou držet jednu frekvenci a neblikat. Spotřebovává více energie.
steady-refresh-prompt-title = Zjištěn displej s G-SYNC
steady-refresh-prompt-body = Serein překresluje jen tehdy, když se něco změní, a displej s G-SYNC proto může blikat, dokud je Serein aktivním oknem. Stálá obnovovací frekvence tomu zabrání vykreslováním na obnovovací frekvenci displeje, spotřebuje ale více energie. Zapnout ji?
steady-refresh-prompt-turn-on = Zapnout
steady-refresh-prompt-keep-off = Ne, děkuji
steady-refresh-prompt-settings = Později to můžete změnit v Nastavení v části { $page } > { $group }.
gpu-automatic = Automaticky
gpu-high-performance = Vysoký výkon
gpu-power-saving = Úspora energie
gpu-automatic-description = Nechá Serein vybrat grafický procesor, který dokáže vykreslit toto okno.
gpu-high-performance-description = Použije samostatnou grafickou kartu, pokud je dostupná.
gpu-power-saving-description = Použije integrovanou grafiku a šetří baterii.
direct-messages = Přímé zprávy
find-conversation = Najít nebo začít konverzaci
boost-goal = Cíl boostů
boost-goal-count = { $boosts }/{ $goal } boostů
boost-goal-boosts = { $count ->
    [one] { $count } boost
    [few] { $count } boosty
   *[other] { $count } boostů
}
boost-goal-complete = Cíl boostů 🎉
find-conversation-tooltip = Hledat v načtených konverzacích (Ctrl/Cmd+K)
friends = Přátelé
members = Členové
retry-shortcuts = Zkusit zkratky znovu
profile-and-status = Profil a stav
user-settings = Uživatelská nastavení
your-account = Váš účet
reconnecting = Obnovování připojení…
hide-chat = Skrýt chat
show-chat = Zobrazit chat
guild-folders-mentions-above = Přejít na nepřečtené zmínky nahoře
guild-folders-mentions-below = Přejít na nepřečtené zmínky dole
settings-text-size-chat = Zprávy v chatu
settings-text-size-channels = Seznam kanálů
settings-text-size-members = Seznam členů
search-conversation = Hledat v této konverzaci
show-member-list = Zobrazit seznam členů
pinned-messages = Připnuté zprávy
threads = Vlákna

channel-pill-thread = Vlákno
channel-pill-forum = Fórum
channel-pill-post = Příspěvek
channel-pill-message = zpráva
reload-history = Načíst historii znovu
jump-to-first-message = Přejít na první zprávu
in-a-call = V hovoru
members-description = Všichni s přístupem k této konverzaci.
choose-conversation-people = Vyberte konverzaci, chcete-li zobrazit její členy.
people-unavailable = Členové této konverzace nejsou dostupní.
loading-people = Načítání členů…
no-people = Pro toto zobrazení nebyli vráceni žádní členové.
status-online = Online
status-offline = Offline
status-idle = Nečinný
status-dnd = Nerušit
role = Role
no-conversations = Nejsou zde dostupné žádné konverzace.
open-in-discord = Otevřít v Discordu
new = Nové
members-count = členů
members-heading = Členové
no-conversation-selected = Není vybrána žádná konverzace
select-conversation = Vyberte kanál nebo přímou zprávu ze seznamu.
friends-online = Online
friends-all = Všichni
friends-pending = Čekající
friends-blocked-ignored = Blokovaní a ignorovaní
friends-add = Přidat přítele
friends-search = Hledat
friends-add-description = Přátele můžete přidat pomocí jejich uživatelského jména na Discordu.
friends-username = Uživatelské jméno
friends-enter-username = Zadejte uživatelské jméno
friends-sending = Odesílání…
friends-send-request = Poslat žádost o přátelství
friends-reconnect = Před odesláním žádosti o přátelství obnovte připojení.
friends-notes-unsupported = Osobní poznámky k žádostem zatím nejsou podporovány.
friends-other-places = Další místa, kde najít přátele
friends-discover-description = Neznáte uživatelské jméno? Objevte veřejné komunity na Discordu.
friends-explore-servers = Prozkoumat veřejné servery ↗
friends-incoming = Příchozí
friends-outgoing = Odchozí
friends-search-requests = Hledat žádosti
friends-requests-unavailable = Žádosti o přátelství zatím nejsou dostupné.
friends-no-request-search = Vašemu hledání neodpovídají žádné žádosti.
friends-no-outgoing = Žádné odchozí žádosti o přátelství.
friends-no-incoming = Žádné příchozí žádosti o přátelství.
friends-new-requests = Nové žádosti se zobrazí zde.
friends-try-different = Zkuste jiné jméno nebo uživatelské jméno.
friends-incoming-request = Příchozí žádost o přátelství
friends-outgoing-request = Odchozí žádost o přátelství
friends-accept-request = Přijmout žádost
friends-decline-request = Odmítnout žádost
friends-cancel-request = Zrušit žádost
friends-dismiss-warning = Zavřít upozornění na stav přátel
friends-status-warning = Stav online a aktivitu některých přátel se nepodařilo načíst. Seznam online uživatelů nemusí být úplný.
friends-all-heading = Všichni přátelé
friends-blocked-heading = Blokovaní a ignorovaní
friends-blocked-unavailable = Blokovaní a ignorovaní uživatelé zatím nejsou dostupní.
friends-unavailable = Přátelé zatím nejsou dostupní.
friends-no-blocked-search = Vašemu hledání neodpovídají žádní blokovaní ani ignorovaní uživatelé.
friends-no-search = Vašemu hledání neodpovídají žádní přátelé.
friends-no-blocked = Žádní blokovaní ani ignorovaní uživatelé.
friends-none-yet = Zatím nemáte žádné přátele.
friends-none-online = Žádní přátelé nyní nejsou online.
friends-blocked-help = Lidé, které zablokujete nebo ignorujete, se zobrazí zde.
friends-add-help = Přátele přidáte podle uživatelského jména na kartě Přidat přítele.
friends-ignored = Ignorován
friends-blocked = Zablokován
friends-presence-unavailable = Stav není dostupný
friends-message = Zpráva
friends-no-open-dm = S tímto přítelem není otevřena přímá zpráva
friends-more = Další

# Semantic application strings. Keys stay stable when English copy changes.

## crates/ui/src/account_badge.rs
# Context: name
account-badge-app = APP
# Context: name
account-badge-app-description = Zpráva generovaná aplikací
# Context: name
account-badge-bot-description = Bot účet
# Context: name
account-badge-verified-bot-description = Ověřený bot účet
account-badge-webhook = WEBHOOK
# Context: name
account-badge-webhook-description = Autor webhooku
owner-badge-server = Vlastník serveru
owner-badge-group-dm = Vlastník skupinového chatu

## crates/ui/src/account_menu.rs
# Context: account_identity_card
account-menu-account-identity-card-loading-profile = Načítání profilu…
# Context: account_identity_card
account-menu-account-identity-card-reload-profile = Znovu načíst profil
# Context: account_menu
account-menu-account-menu-custom-status = Vlastní stav
# Context: account_menu
account-menu-account-menu-shown-next-to-your-name-across-discord = Zobrazuje se vedle vašeho jména v Discordu.
# Context: account_switcher
account-menu-account-switcher-add-an-account = Přidat účet
# Context: account_switcher_row
account-menu-account-switcher-row-forget = Odebrat
# Context: account_switcher_row
account-menu-account-switcher-row-forget-this-account-on-this-device = Zapomenout tento účet na tomto zařízení
# Context: account_switcher_row
account-menu-account-switcher-row-switch-to = Přepnout na
# Context: account_switcher
account-menu-account-switcher-switch-accounts = Přepnout účty
# Context: clears_at
account-menu-clears-at-at = v
# Context: clears_at
account-menu-clears-at-tomorrow = zítra
# Context: custom_status_actions
account-menu-custom-status-actions-apply = Použít
# Context: custom_status_actions
account-menu-custom-status-actions-clear = Vymazat
# Context: account_custom_status_row
account-menu-custom-status-edit = Upravit vlastní stav
# Context: custom_status_editor
account-menu-custom-status-editor-clear-after = Po vymazání
# Context: custom_status_editor
account-menu-custom-status-editor-no-custom-status = Žádný vlastní stav
# Context: custom_status_editor
account-menu-custom-status-editor-serein-clears-it = Serein jej vymaže
# Context: custom_status_editor
account-menu-custom-status-editor-status-text = Stavový text
# Context: custom_status_editor
account-menu-custom-status-editor-use-up-to-128-characters-without-control-characters = Použijte až 128 znaků bez řídicích znaků.
# Context: custom_status_editor
account-menu-custom-status-editor-what-s-on-your-mind = co máš na srdci?
# Context: account_custom_status_row
account-menu-custom-status-set = Nastavit vlastní stav
# Context: label
account-menu-label-1-hour = 1 hodina
# Context: label
account-menu-label-30-minutes = 30 minut
# Context: label
account-menu-label-4-hours = 4 hodiny
# Context: label
account-menu-label-don-t-clear = Nemazat
# Context: label
account-menu-label-today = Dnes
# Context: expire_own_status
account-menu-presence-dnd-ended = Režim Nerušit skončil
# Context: presence_menu
account-menu-presence-duration-1-hour = Na 1 hodinu
# Context: presence_menu
account-menu-presence-duration-15-minutes = Na 15 minut
# Context: presence_menu
account-menu-presence-duration-24-hours = Na 24 hodin
# Context: presence_menu
account-menu-presence-duration-3-days = Na 3 dny
# Context: presence_menu
account-menu-presence-duration-8-hours = Na 8 hodin
# Context: presence_menu
account-menu-presence-duration-forever = Navždy
# Context: presence_menu
account-menu-presence-menu-you-will-appear-offline = Budete se zobrazovat jako offline
# Context: presence_menu
account-menu-presence-menu-you-will-not-receive-desktop-notifications = Nebudete dostávat oznámení na ploše
# Context: presence_menu
account-menu-presence-until = Do { $time }
# Context: presence_menu
account-menu-presence-until-tomorrow = Do zítřka v { $time }
# Context: presence_menu
account-menu-presence-until-date = Do { $date } v { $time }
# Context: account_status_row
account-menu-status-invisible = Neviditelný

## crates/ui/src/archives.rs
# Context: show
archives-active-threads = AKTIVNÍ VLÁKNA
# Context: show
archives-show-active-threads-come-from-the-session-older-threads-load-25 = Aktivní vlákna pocházejí z relace; starší vlákna se načítají 25 najednou. Otevření načte zprávy bez připojení.
# Context: show
archives-show-archives-active-threads = archivuje aktivní vlákna
# Context: show
archives-show-archives-are-unavailable-while-disconnected-or-without-channel-access = Při odpojení nebo bez přístupu ke kanálu nejsou archivy dostupné.
# Context: show
archives-show-close = Zavřít
# Context: show
archives-show-create = Vytvořit
# Context: show
archives-show-loading-older-threads = Načítání starších vláken…
# Context: show
archives-show-no-active-thread-matches-this-search = Tomuto vyhledávání neodpovídá žádné aktivní vlákno.
# Context: show
archives-show-no-older-threads-reported-by-the-service = Služba nenahlásila žádná starší vlákna.
# Context: show
archives-show-no-older-threads-returned = Nevrátila se žádná starší vlákna.
archives-show-no-older-thread-matches-this-search = Tomuto hledání neodpovídá žádné starší vlákno.
# Context: show
archives-show-older-threads = STARŠÍ VLÁKNA
# Context: show
archives-show-private-archives-require-permission-from-the-service = Soukromé archivy vyžadují povolení od služby.
# Context: show
archives-show-search-for-thread-name = Vyhledejte název vlákna
# Context: show
archives-show-threads = Vlákna
# Context: show
archives-show-you-cannot-start-a-thread-in-this-channel = V tomto kanálu nemůžete zahájit vlákno.
# Context: thread_card
archives-thread-card-open-thread = Otevřete vlákno
# Context: thread_card
archives-thread-card-started-by = Zahájil

## crates/ui/src/attachments.rs
# Context: download_button
attachments-download-button-a-download-is-already-active = Stahování je již aktivní
# Context: download_button
attachments-download-button-choose-where-to-save-this-file-up-to-1-gib = Vyberte, kam chcete tento soubor uložit · až 1 GiB
# Context: download_button
attachments-download-button-download = Stáhnout
# Context: download_button
attachments-download-button-downloads-are-disabled-for-synthetic-attachments = U syntetických příloh je stahování zakázáno
# Context: media_menu
attachments-media-menu-a-media-transfer-is-already-active = Již probíhá přenos média
# Context: media_menu
attachments-media-menu-copy-image = Kopírovat obrázek
# Context: media_menu
attachments-media-menu-copy-link = Zkopírujte odkaz
# Context: media_menu
attachments-media-menu-copy-video = Kopírovat video
# Context: media_menu
attachments-media-menu-open-original = Otevřít originál…
# Context: media_menu
attachments-media-menu-save-image-as = Uložit obrázek jako…
# Context: media_menu
attachments-media-menu-save-video-as = Uložit video jako…
# Context: media_menu
attachments-media-menu-unavailable-for-synthetic-attachments = Nedostupné pro syntetické přílohy
# Context: open_original
attachments-open-original-open-original = Otevřít originál…
# Context: pending_card
attachments-mark-spoiler = Označit přílohu jako spoiler
attachments-remove-spoiler = Zrušit označení spoileru
attachments-spoiler-label = Spoiler
attachments-reveal-spoiler-hint = Kliknutím odkryjete spoiler
attachments-pending-card-remove-attachment = Odstraňte přílohu
# Context: pending_viewer
attachments-pending-viewer-full-size-unavailable = Náhled v plné velikosti není k dispozici
attachments-pending-viewer-loading = Načítání obrázku…
attachments-pending-viewer-close = Zavřít (Esc)
attachments-loading-card-preparing = Připravuje se…
# Context: show_status
attachments-show-status-cancel-download = Zrušit stahování
# Context: show_status
attachments-show-status-dismiss = Zavřít
# Context: viewer
attachments-viewer-a-download-is-already-active = Stahování je již aktivní
# Context: viewer
attachments-viewer-cancel = Zrušit
# Context: viewer
attachments-viewer-downloads-are-disabled-for-synthetic-attachments = U syntetických příloh je stahování zakázáno
# Context: viewer
attachments-viewer-open-in-browser = Otevřít v prohlížeči
# Context: viewer
attachments-viewer-zoom-in = Přiblížit
# Context: viewer
attachments-viewer-more = Další
# Context: viewer
attachments-viewer-copy-media-link = Kopírovat odkaz na médium
# Context: viewer
attachments-viewer-view-details = Zobrazit podrobnosti
# Context: viewer
attachments-viewer-filename = Název souboru
# Context: viewer
attachments-viewer-size = Velikost
# Context: viewer
attachments-viewer-copy-attachment-id = Kopírovat ID přílohy
# Context: viewer
attachments-viewer-scroll-to-zoom-drag-to-pan-double-click-to-reset = Posunutím zvětšíte · Přetažením posunete · Dvojitým kliknutím resetujete

## crates/ui/src/audio.rs
# Context: show
audio-show-loading-audio = Načítání zvuku…
# Context: show
audio-show-seek = Hledat
# Context: show
audio-show-volume = Hlasitost
# Context: waveform
audio-waveform-seek-voice-message = Vyhledejte hlasovou zprávu

## crates/ui/src/avatars.rs
# Context: show_profile_avatar
avatars-show-profile-avatar-server-profile-picture = Profilový obrázek serveru
# Context: sticker_image
avatars-sticker-image-image-unavailable = Obrázek není k dispozici

## crates/ui/src/categories.rs
# Context: category_header
categories-category-header-category = kategorie
# Context: category_header
categories-category-header-channels = kanály
# Context: category_header
categories-category-header-collapse = Kolaps
# Context: category_header
categories-category-header-collapsed = se zhroutil
# Context: category_header
categories-category-header-expand = Rozšířit
# Context: category_header
categories-category-header-expanded = rozšířený
# Context: channel_list
categories-channel-list-notifications = oznámení
# Context: channel_list
categories-channel-list-unread = , nepřečteno
# Context: paint_shelf_rule
categories-paint-shelf-rule-announcement-channel = Kanál oznámení
# Context: paint_shelf_rule
categories-paint-shelf-rule-direct-message = Soukromá zpráva
# Context: paint_shelf_rule
categories-paint-shelf-rule-directory-not-implemented = Adresář · není implementován
# Context: paint_shelf_rule
categories-paint-shelf-rule-forum-loaded-posts = Fórum · načtené příspěvky
# Context: paint_shelf_rule
categories-paint-shelf-rule-group-direct-message = Skupinová soukromá zpráva
# Context: paint_shelf_rule
categories-paint-shelf-rule-media-loaded-posts = Média · načtené příspěvky
# Context: paint_shelf_rule
categories-paint-shelf-rule-server-voice-channel = Hlasový kanál serveru
# Context: paint_shelf_rule
categories-paint-shelf-rule-stage-channel = Pódium
# Context: paint_shelf_rule
categories-paint-shelf-rule-text-channel = Textový kanál
# Context: paint_shelf_rule
categories-paint-shelf-rule-thread = Vlákno
# Context: paint_shelf_rule
categories-paint-shelf-rule-unknown-channel-type-not-implemented = Neznámý typ kanálu · není implementován

## crates/ui/src/shortcuts.rs
# Context: key
channel-list-heading-direct-messages = Přímé zprávy
# Context: key
channel-list-heading-favorites = Oblíbené
# Context: key
channel-list-heading-pinned = Připnuté
# Context: label
message-requests-title = Žádosti o zprávy
# Context: label
message-request-accept = Přijmout
# Context: label
message-request-ignore = Ignorovat
# Context: label
message-request-banner = Tato osoba zatím není váš přítel. Přijetím přesunete konverzaci mezi přímé zprávy.
# Context: label
message-request-title = Žádost o zprávu
# Context: label
message-requests-tab-requests = Žádosti
# Context: label
message-requests-tab-spam = Spam
# Context: label
message-requests-pending = Čekající žádosti
# Context: label
message-requests-accept = Přijmout zprávu
# Context: label
message-requests-none = Žádné čekající žádosti
# Context: label
message-requests-none-help = Tady se objeví soukromé zprávy od lidí, které možná neznáte.
# Context: label
message-requests-no-spam = Žádný spam
# Context: label
message-requests-no-spam-help = Tady se objeví žádosti, které Discord označí jako spam.
# Context: label
message-requests-age-minutes = před {$count} min
# Context: label
message-requests-age-hours = před {$count} h
# Context: label
message-requests-age-days = před {$count} d
# Context: label
message-requests-age-month = před více než 30 d
# Count of servers shared with the sender of a message request.
message-requests-mutual-servers =
    { $count ->
        [one] { $count } společný server
        [few] { $count } společné servery
       *[other] { $count } společných serverů
    }

## crates/ui/src/channel_menu.rs
# Context: context
channel-menu-context-add-to-favorites = Přidat do oblíbených
channel-menu-context-remove-from-channel-list = Odebrat ze seznamu kanálů
channel-menu-context-add-to-channel-list = Přidat do seznamu kanálů
channel-browser-title = Procházet kanály
channel-browser-show-all-channels = Zobrazit všechny kanály
channel-browser-search = Hledat kanály
channel-browser-follow-category = Sledovat kategorii
channel-browser-saving = Ukládání…
channel-browser-unavailable = Nastavení seznamu kanálů teď není k dispozici.
# Context: context
channel-menu-context-copy-channel-id = Kopírovat ID kanálu
# Context: context
channel-menu-context-copy-link = Kopírovat odkaz
# Context: context
channel-menu-context-create-category = Vytvořit kategorii
# Context: context
channel-menu-context-create-channel = Vytvořit kanál
# Context: context
channel-menu-context-edit-category = Upravit kategorii
# Context: context
channel-menu-context-edit-channel = Upravit kanál
# Context: context
# Context: context
channel-menu-context-invite-to-channel = Pozvat do kanálu
# Context: context
channel-menu-context-mark-as-read = Označit jako přečtené
# Context: context
channel-menu-context-mute-channel = Ztlumit kanál
# Context: context
channel-menu-context-notification-settings = Nastavení oznámení
# Context: context
channel-menu-context-remove-from-favorites = Odebrat z oblíbených
# Context: context
channel-menu-context-unmute-channel = Zrušit ztlumení kanálu
# Context: context
channel-menu-context-until-i-turn-it-back-on = Dokud to znovu nezapnu
# Context: show
channel-menu-delete-category-confirm = Smazat { $name }? Jeho kanály zůstanou na serveru. Toto nelze vrátit zpět.
# Context: show
channel-menu-delete-channel-confirm = Opravdu chcete smazat #{ $name }? Jeho zprávy budou trvale smazány. Toto nelze vrátit zpět.
# Context: editor
channel-menu-editor-overview = Přehled
# Context: navigation
channel-menu-navigation-delete-category = Odstranit kategorii
# Context: navigation
channel-menu-navigation-delete-channel = Odstranit kanál
# Context: overview
channel-menu-overview-age-restricted-channel = Věkově omezený kanál
# Context: overview
channel-menu-overview-category-name = Název kategorie
# Context: overview
channel-menu-overview-channel-name = Název kanálu
# Context: overview
channel-menu-overview-channel-type = Typ kanálu
# Context: overview
channel-menu-overview-let-everyone-know-how-to-use-this-channel = Dejte všem vědět, jak tento kanál používat
# Context: overview
channel-menu-overview-members-must-confirm-they-are-of-age-before-viewing = Členové musí před zobrazením potvrdit, že jsou plnoletí.
# Context: overview
channel-menu-overview-members-will-be-restricted-to-one-message-in-this-interval = Členové budou v tomto intervalu omezeni na jednu zprávu.
# Context: overview
channel-menu-overview-new-category = nová kategorie
# Context: overview
channel-menu-overview-new-channel = nový kanál
# Context: overview
channel-menu-overview-slowmode = Pomalý režim
# Context: overview
channel-menu-overview-topic = Téma
# Context: report_capacity
channel-menu-report-capacity-all-messages = Všechny zprávy
# Context: report_capacity
channel-menu-report-capacity-create-channel = Vytvořit kanál
# Context: report_capacity
channel-menu-report-capacity-delete-category = Odstranit kategorii
# Context: report_capacity
channel-menu-report-capacity-delete-channel = Odstranit kanál
# Context: report_capacity
channel-menu-report-capacity-duplicate-category = Duplikovat kategorii
# Context: report_capacity
channel-menu-report-capacity-duplicate-channel = Duplikovat kanál
# Context: report_capacity
channel-menu-report-capacity-for-1-hour = Na 1 hodinu
# Context: report_capacity
channel-menu-report-capacity-for-15-minutes = Na 15 minut
# Context: report_capacity
channel-menu-report-capacity-for-24-hours = Na 24 hodin
# Context: report_capacity
channel-menu-report-capacity-for-3-hours = Na 3 hodiny
# Context: report_capacity
channel-menu-report-capacity-for-8-hours = Na 8 hodin
# Context: report_capacity
channel-menu-report-capacity-nothing = Nic
# Context: report_capacity
channel-menu-report-capacity-only-mentions = Jen @zmínky
# Context: report_capacity
channel-menu-report-capacity-use-server-default = Použít výchozí nastavení serveru
# Context: show
channel-menu-show-at-the-top-of-this-server-uses-server-permissions = V horní části tohoto serveru · používá oprávnění serveru
# Context: show
channel-menu-show-cancel = Zrušit
# Context: show
channel-menu-show-channel-settings-could-not-be-loaded = Nastavení kanálu nelze načíst.
# Context: show
channel-menu-show-channel-settings-need-to-be-refreshed-before-saving-reloading-replaces = Před uložením je třeba obnovit nastavení kanálu. Tento koncept nahradí opětovné načtení.
# Context: show
channel-menu-show-close = Zavřít
# Context: show_feedback
channel-menu-show-feedback-channel-action = Akce kanálu
# Context: show_feedback
channel-menu-show-feedback-dismiss = Zavřít
# Context: show
channel-menu-show-in-this-channels-category-inherits-category-permissions = V kategorii tohoto kanálu · zdědí oprávnění kategorie
# Context: show
channel-menu-show-loading-channel-settings = Načítání nastavení kanálu…
# Context: show
channel-menu-show-offline-preview-no-server-changes = Offline náhled · žádné změny na serveru
# Context: show
channel-menu-show-reload-channel = Znovu načíst kanál
# Context: show
channel-menu-show-retry = Zkuste to znovu
# Context: show
channel-menu-show-you-no-longer-have-permission-to-manage-this-channel = Ke správě tohoto kanálu již nemáte oprávnění.
# Context: sidebar_context
channel-menu-sidebar-context-hide-muted-channels = Skrýt ztlumené kanály
# Context: sidebar_context
channel-menu-sidebar-context-invite-to-server = Pozvat na server

## crates/ui/src/channel_permissions.rs
# Context: add
channel-permissions-add-add-reactions = Přidat reakce
# Context: add
channel-permissions-add-allow = Povolit
# Context: add
channel-permissions-add-allows-emoji-from-other-servers = Umožňuje emotikony z jiných serverů.
# Context: add
channel-permissions-add-allows-members-to-add-new-emoji-reactions = Umožňuje členům přidávat nové reakce na emotikony.
# Context: add
# Context: add
channel-permissions-add-allows-members-to-create-edit-and-delete-webhooks = Umožňuje členům vytvářet, upravovat a mazat webhooky.
# Context: add
channel-permissions-add-allows-members-to-deafen-others-in-voice-channels = Umožňuje členům ohlušit ostatní v hlasových kanálech.
# Context: add
channel-permissions-add-allows-members-to-delete-others-messages = Umožňuje členům mazat zprávy ostatních.
# Context: add
# Context: add
channel-permissions-add-allows-members-to-invite-people-to-this-server = Umožňuje členům zvát lidi na tento server.
# Context: add
channel-permissions-add-allows-members-to-join-voice-channels = Umožňuje členům připojit se k hlasovým kanálům.
# Context: add
channel-permissions-add-allows-members-to-manage-and-delete-threads = Umožňuje členům spravovat a odstraňovat vlákna.
# Context: add
channel-permissions-add-allows-members-to-move-others-between-voice-channels = Umožňuje členům přesouvat ostatní mezi hlasovými kanály.
# Context: add
channel-permissions-add-allows-members-to-mute-others-in-voice-channels = Umožňuje členům ztlumit ostatní v hlasových kanálech.
# Context: add
channel-permissions-add-allows-members-to-pin-and-unpin-messages = Umožňuje členům připínat a odepínat zprávy.
# Context: add
channel-permissions-add-allows-members-to-read-previous-messages = Umožňuje členům číst předchozí zprávy.
# Context: add
channel-permissions-add-allows-members-to-reply-in-threads = Umožňuje členům odpovídat ve vláknech.
# Context: add
channel-permissions-add-allows-members-to-send-messages-in-these-channels = Umožňuje členům posílat zprávy v těchto kanálech.
# Context: add
channel-permissions-add-allows-members-to-share-video-and-their-screen = Umožňuje členům sdílet video a jejich obrazovku.
# Context: add
channel-permissions-add-allows-members-to-speak-in-voice-channels = Umožňuje členům mluvit v hlasových kanálech.
# Context: add
channel-permissions-add-allows-members-to-start-private-threads = Umožňuje členům zakládat soukromá vlákna.
# Context: add
channel-permissions-add-allows-members-to-start-public-threads = Umožňuje členům zakládat veřejná vlákna.
# Context: add
channel-permissions-add-allows-members-to-upload-files-and-media = Umožňuje členům nahrávat soubory a média.
# Context: add
# Context: add
channel-permissions-add-allows-mentions-that-notify-everyone-or-entire-roles = Umožňuje zmínky, které upozorní všechny nebo celé role.
# Context: add
channel-permissions-add-allows-messages-read-aloud-with-text-to-speech = Umožňuje číst zprávy nahlas pomocí převodu textu na řeč.
# Context: add
channel-permissions-add-allows-speaking-without-push-to-talk = Umožňuje mluvit bez push-to-talk.
# Context: add
channel-permissions-add-allows-stickers-from-other-servers = Umožňuje nálepky z jiných serverů.
# Context: add
channel-permissions-add-attach-files = Připojit soubory
# Context: add
channel-permissions-add-connect = Připojit
# Context: add
channel-permissions-add-create-invite = Vytvořit pozvánku
# Context: add
channel-permissions-add-create-private-threads = Vytvořte soukromá vlákna
# Context: add
channel-permissions-add-create-public-threads = Vytvářejte veřejná vlákna
# Context: add
channel-permissions-add-deafen-members = Neslyšící členové
# Context: add
channel-permissions-add-deny = Odmítnout
# Context: add
channel-permissions-add-embed-links = Vložit odkazy
# Context: add
channel-permissions-add-general-category-permissions = Obecná oprávnění kategorie
# Context: add
channel-permissions-add-general-channel-permissions = Obecná oprávnění kanálu
# Context: add
channel-permissions-add-inherit = Zdědit
# Context: add
channel-permissions-add-manage-channels = Správa kanálů
# Context: add
channel-permissions-add-manage-messages = Správa zpráv
# Context: add
channel-permissions-add-manage-permissions = Spravovat oprávnění
# Context: add
channel-permissions-add-manage-threads = Správa vláken
# Context: add
channel-permissions-add-manage-webhooks = Správa webhooků
# Context: add
channel-permissions-add-membership-permissions = Členská oprávnění
# Context: add
channel-permissions-add-mention-everyone-here-and-all-roles = Uveďte @všichni, @zde a Všechny role
# Context: add
channel-permissions-add-move-members = Přesunout členy
# Context: add
channel-permissions-add-mute-members = Ignorovat členy
# Context: add
channel-permissions-add-pin-messages = Připnout zprávy
# Context: add
channel-permissions-add-read-message-history = Přečtěte si historii zpráv
# Context: add
channel-permissions-add-send-messages = Posílejte zprávy
# Context: add
channel-permissions-add-send-messages-in-threads = Posílejte zprávy ve vláknech
# Context: add
channel-permissions-add-send-text-to-speech-messages = Odesílejte zprávy typu Text-to-Speech
# Context: add
channel-permissions-add-shows-previews-for-links-members-send = Zobrazuje náhledy odkazů odesílaných členy.
# Context: add
channel-permissions-add-speak = Mluvit
# Context: add
channel-permissions-add-text-channel-permissions = Oprávnění textového kanálu
# Context: add
channel-permissions-add-use-external-emoji = Použijte externí Emoji
# Context: add
channel-permissions-add-use-external-stickers = Použijte externí nálepky
# Context: add
channel-permissions-add-use-voice-activity = Použijte Hlasovou aktivitu
# Context: add
channel-permissions-add-video = Video
# Context: add
channel-permissions-add-view-channels = Zobrazit kanály
# Context: add
channel-permissions-add-voice-channel-permissions = Oprávnění hlasového kanálu
# Context: permissions
channel-permissions-permissions-remove-role-member = Odebrat roli / člena
# Context: show
channel-permissions-show-advanced-permissions = Pokročilá oprávnění
# Context: show
channel-permissions-show-only-selected-members-and-roles-can-view-this-category-synced = Tuto kategorii mohou zobrazit pouze vybraní členové a role. Synchronizované kanály se řídí jeho oprávněními.
# Context: show
channel-permissions-show-only-selected-members-and-roles-can-view-this-channel-administrators = Tento kanál mohou zobrazit pouze vybraní členové a role. Administrátoři si ponechávají přístup.
# Context: show
channel-permissions-show-private-category = Soukromá kategorie
# Context: show
channel-permissions-show-private-channel = Soukromý kanál
# Context: show
channel-permissions-show-you-need-manage-channels-and-manage-permissions-to-change-these = Ke změně těchto nastavení potřebujete Spravovat kanály a Spravovat oprávnění.
# Context: targets
# Context: targets
channel-permissions-targets-add-role-or-member = Přidat roli nebo člena
# Context: targets
channel-permissions-targets-member = Člen
# Context: targets
# Context: targets
# Context: targets
channel-permissions-targets-roles-members = Role/členové
# Context: targets
channel-access-title = Kdo má přístup k tomuto kanálu?
channel-access-category = Kdo má přístup k této kategorii?
channel-access-add = Přidat členy nebo role
channel-access-remove = Odebrat přímý přístup
channel-access-inherited = Po odebrání přímého přístupu může zůstat přístup přes role. Zobrazují se jen načtení členové.
channel-access-unavailable = Členy se nepodařilo vyhledat. Můžete zadat ID člena.
channel-access-search = Hledat role nebo členy

## crates/ui/src/components.rs
# Context: dialogs
components-dialogs-submit = Předložit
# Context: dialogs
components-dialogs-submitting = Odesílání…
# Context: field
components-field-allowed-files = Povolené soubory
# Context: field
components-field-choose-files = Vyberte soubory…
# Context: field
components-field-confirm = Potvrdit
# Context: field
components-field-unsupported-form-field-type = Nepodporovaný typ pole formuláře
# Context: select
components-select-choose-options = Vyberte možnosti
# Context: select
components-select-clear-selection = Vymazat výběr
# Context: select
components-select-no-matching-options-loaded = Nebyly načteny žádné odpovídající možnosti
# Context: select
components-select-refine-your-search-to-see-more-results = Upřesněte vyhledávání, abyste viděli více výsledků
# Context: select
components-select-search-options = Možnosti vyhledávání
# Context: select
components-select-type-to-search-members-available-roles-and-channels-are-listed = Zadejte pro vyhledávání členů; jsou uvedeny dostupné role a kanály
# Context: show_component
components-show-component-reveal-spoiler-component = Odhalte součást spoileru
# Context: show_component
components-show-component-reveal-spoiler-media = Odhalte spoilerová média
# Context: show_component
components-show-component-submit-selection = Odeslat výběr
# Context: show_component
components-show-component-unsupported-component-type = Nepodporovaný typ součásti
# Context: show_media
components-show-media-open-media = Otevřete médium
# Context: show_media
components-show-media-reveal-spoiler-attachment = Odhalit připevnění spoileru

## crates/ui/src/contact_editor.rs
# Context: show
contact-editor-show-add-something-to-remember = Přidejte něco na památku…
# Context: show
contact-editor-show-cancel = Zrušit
# Context: show
contact-editor-show-connection-refreshed-reload-the-saved-note-before-saving-your-draft = Připojení obnoveno. Před uložením znovu načtěte uloženou poznámku; váš koncept je zachován.
# Context: show
contact-editor-show-could-not-load-the-note-your-existing-note-has-not = Poznámku se nepodařilo načíst. Vaše stávající poznámka nebyla změněna.
# Context: show
contact-editor-show-enter-a-nickname = Zadejte přezdívku
# Context: show
contact-editor-show-friend-nickname = Přezdívka přítele
# Context: show
contact-editor-show-loading-note = Načítání poznámky…
# Context: show
contact-editor-show-nickname = Přezdívka
# Context: show
contact-editor-show-note = Poznámka
# Context: show
contact-editor-show-only-you-can-see-this-nickname-it-does-not-change = Tuto přezdívku vidíte pouze vy. Nezmění jejich název serveru.
# Context: show
contact-editor-show-only-you-can-see-this-note-it-is-saved-to = Tuto poznámku můžete vidět pouze vy. Uloží se na váš Discord účet.
# Context: show
contact-editor-show-reload-saved-note = Znovu načíst uloženou poznámku
# Context: show
contact-editor-show-retry = Zkuste to znovu
# Context: show
contact-editor-show-save = Uložit
# Context: show
contact-editor-show-saving = Ukládání…
# Context: show
contact-editor-show-this-user-is-no-longer-a-confirmed-friend = Tento uživatel již není potvrzeným přítelem.

## crates/ui/src/design.rs
# Context: account_row_with_remove
design-account-row-with-remove-forget = Odebrat
# Context: account_row_with_remove
design-account-row-with-remove-forget-this-account-on-this-device = Zapomenout tento účet na tomto zařízení
# Context: color_edit
design-color-edit-hex-color-rrggbb-click-to-type-or-paste = Barva hex: #RRGGBB. Klepnutím zadejte nebo vložte.
# Context: save_bar
design-save-bar-careful-you-have-unsaved-changes = Pozor – máte neuložené změny!
design-save-bar-save-changes = Uložit změny
design-save-bar-reset = Obnovit

## crates/ui/src/dialog.rs
# Context: header
dialog-header-close-dialog-esc = Zavřít dialog (Esc)
# Context: module
dialog-module-cancel = Zrušit
# Context: module
dialog-module-delete = Vymazat
# Context: module
dialog-module-delete-channel = Smazat kanál?
# Context: module
dialog-module-this-cannot-be-undone = Toto nelze vrátit zpět.

## crates/ui/src/embeds.rs
# Context: gallery
embeds-gallery-of = z
# Context: gallery
embeds-gallery-open-embed-image = Otevřít vložený obrázek
# Context: gallery
embeds-gallery-open-image = Otevřít obrázek…
# Context: image_preview
embeds-image-preview-image-actions = Akce s obrázky
# Context: link
embeds-link-open-link = Otevřít odkaz…
# Context: show
embeds-show-additional-embed-content-is-not-supported = Další vložený obsah není podporován
# Context: poll_result
embeds-poll-result-winning-answer = Vítězná odpověď
# Context: poll_result
embeds-poll-result-tie = Žádná odpověď nevyhrála
# Context: poll_result
embeds-poll-result-no-votes = Nikdo nehlasoval
# Context: poll_result
embeds-poll-result-view-poll = Zobrazit anketu
# Context: show
embeds-show-embed-display-limited = Vložení zobrazení omezeno
# Context: show
embeds-show-favorite-gif = Oblíbený GIF
# Context: show
embeds-show-open-image = Otevřít obrázek
# Context: show
embeds-show-open-image-2 = Otevřít obrázek…
# Context: show
embeds-show-remove-from-gif-favorites = Odebrat z oblíbených GIFů
# Context: show
embeds-show-save-to-gif-favorites = Uložit do oblíbených GIFů
# Context: show
embeds-show-video-preview-playback-opens-in-your-browser = Náhled videa · přehrávání se otevře ve vašem prohlížeči
# Context: text
embeds-text-text-display-limited = Omezené zobrazení textu

## crates/ui/src/emoji_details.rs
# Context: hover_card
emoji-details-hover-card-click-to-learn-more = Kliknutím zobrazíte více
# Context: show
emoji-details-show-a-custom-emoji = Vlastní emotikony.
# Context: show
emoji-details-show-a-default-emoji-you-can-use-this-emoji-everywhere-on = Výchozí emodži. Tento emotikon můžete použít všude na Discordu.
# Context: show
emoji-details-show-copy-emoji = Kopírovat emotikony
# Context: show
emoji-details-show-from = Z
# Context: show
emoji-details-show-source-server-unavailable-in-this-session = Zdrojový server není v této relaci dostupný.

## crates/ui/src/emoji_picker.rs
# Context: gif_body
emoji-picker-gif-body-favorites = Oblíbené
# Context: gif_body
emoji-picker-gif-body-gif-search-needs-a-connected-session = Vyhledávání GIF vyžaduje připojenou relaci.
# Context: gif_body
emoji-picker-gif-body-hover-a-gif-and-press-the-star-to-keep-it = Umístěte kurzor na GIF a stiskněte hvězdičku, aby zde zůstal.
# Context: gif_body
emoji-picker-gif-body-loading-gifs = Načítání GIFů…
# Context: gif_body
emoji-picker-gif-body-no-favorites-yet = Zatím žádné oblíbené
# Context: gif_body
emoji-picker-gif-body-no-gifs-found = Nebyly nalezeny žádné GIFy
# Context: gif_body
emoji-picker-gif-body-searching-klipy = Vyhledávání KLIPY…
# Context: gif_body
emoji-picker-gif-body-trending-gifs = Populární GIFy
# Context: gif_body
emoji-picker-gif-body-retry = Zkusit znovu
# Context: gif_body
emoji-picker-gif-body-no-trending-gifs-right-now = Vyhledejte GIF nebo to zkuste později.
# Context: gif_body
emoji-picker-gif-body-try-a-different-search-term = Zkuste jiný hledaný výraz.
# Context: gif_grid
emoji-picker-gif-grid-favorite = Oblíbený
# Context: gif_grid
emoji-picker-gif-grid-send-gif = Odeslat GIF
# Context: gif_home
emoji-picker-gif-home-loading-trending-categories = Načítání populárních kategorií…
# Context: popup
emoji-picker-popup-back-to-gif-categories = Zpět na kategorie GIF
# Context: popup
emoji-picker-popup-cannot-add-this-reaction-right-now = Tuto reakci nyní nelze přidat
# Context: popup
emoji-picker-popup-click-a-gif-to-send-it-right-away = Kliknutím na GIF jej ihned odešlete
# Context: popup
emoji-picker-popup-emoji = Emoji
# Context: popup
emoji-picker-popup-frequently-used = ČASTO POUŽÍVANÉ
# Context: popup
emoji-picker-popup-hover-a-sticker-to-preview-it = Umístěním kurzoru na nálepku zobrazíte její náhled
# Context: popup
emoji-picker-popup-hover-an-emoji-to-preview-it = Umístěním kurzoru na emotikon zobrazíte jeho náhled
# Context: popup
emoji-picker-popup-no-matching-emoji = Žádné odpovídající emotikony.
# Context: popup
emoji-picker-popup-retry-sticker-packs = Zkuste znovu balíčky nálepek
# Context: popup
emoji-picker-popup-requires-nitro = Zde vyžaduje Nitro
# Context: popup
emoji-picker-popup-search-results = Výsledky vyhledávání
# Context: popup
emoji-picker-popup-showing-the-first-1-000-custom-emoji-refine-your-search = Zobrazuje se prvních 1 000 vlastních emotikonů. Upřesněte vyhledávání a získejte více.
# Context: popup
emoji-picker-popup-standard-emoji = Standardní emotikony
# Context: popup
emoji-picker-popup-this-server-has-no-custom-emoji = Tento server nemá žádné vlastní emotikony.
# Context: popup
emoji-picker-popup-this-server-s-emoji-list-is-not-loaded-yet = Seznam emodži tohoto serveru ještě není načten.
# Context: popup
emoji-picker-search-emoji = Najděte perfektní emotikony
# Context: popup
emoji-picker-search-emoji-label = Vyhledejte emotikony podle názvu
emoji-picker-search-favorites = Hledat v oblíbených
emoji-picker-search-favorites-label = Hledat v oblíbených GIFech
# Context: popup
emoji-picker-search-gifs-label = Hledejte GIFy na KLIPY
# Context: popup
emoji-picker-search-klipy = Hledat KLIPY
# Context: popup
emoji-picker-search-stickers = Najděte perfektní nálepku
# Context: popup
emoji-picker-search-stickers-label = Vyhledejte nálepky podle názvu
# Context: show
emoji-picker-show-insert-an-emoji = Vložte emotikon
# Context: show_reaction
emoji-picker-show-reaction-add-reaction = Přidejte reakci
# Context: show
emoji-picker-show-send-a-gif = Pošlete GIF
# Context: show
emoji-picker-show-send-a-sticker = Pošlete samolepku
# Context: unicode_button_with
emoji-picker-unicode-button-with-choose-emoji = Vyberte emotikony
# Context: unicode_button_with
emoji-picker-unicode-button-with-remove-emoji = Odebrat emotikony
# Context: unicode_button_with
emoji-picker-unicode-button-with-search-emoji = Hledat emotikony

## crates/ui/src/extensions_ui.rs
# Context: card_body
extensions-ui-card-body-active = Aktivní
# Context: card_body
extensions-ui-card-body-apply-this-installed-theme-to-the-app = Použijte tento nainstalovaný motiv na aplikaci.
# Context: card_body
extensions-ui-card-body-by = podle
# Context: card_body
extensions-ui-card-body-cleanup-pending = Čeká se na vyčištění
extensions-ui-card-body-details = Podrobnosti
# Context: card_body
extensions-ui-card-body-enabled = Povoleno
# Context: card_body
extensions-ui-card-body-finish-removing-this-extension-and-its-local-data = Dokončete odstranění tohoto rozšíření a jeho místních dat.
# Context: card_body
extensions-ui-card-body-open-tool = Otevřete nástroj
# Context: card_body
extensions-ui-card-body-ungrouped = Zobrazit položky bez seskupení
# Context: card_body
extensions-ui-card-body-ungrouped-hint = Umístit položky tohoto pluginu přímo do nabídek, panelu zprávy a lišty psaní místo pod jeho názvem v Extensions nebo Tools.
# Context: settings
extensions-ui-plugin-bar-left = Tlačítka pluginů v psaní vlevo
# Context: card_body
extensions-ui-card-body-plugin = Plugin
# Context: card_body
extensions-ui-card-body-remove = Odstranit
# Context: card_body
extensions-ui-card-body-remove-this-theme-and-delete-its-local-data = Odeberte tento motiv a odstraňte jeho místní data.
# Context: card_body
extensions-ui-card-body-removes-this-extension-and-deletes-its-local-data = Odebere toto rozšíření a smaže jeho místní data.
# Context: card_body
extensions-ui-card-body-review-the-new-release-before-it-replaces-this-version = Zkontrolujte nové vydání, než nahradí tuto verzi.
# Context: card_body
extensions-ui-card-body-update = Aktualizovat
# Context: composer_menu
extensions-ui-composer-menu-tools = Nástroje
# Context: consent_modal
extensions-ui-consent-modal-allow-every-listed-permission-to-continue = Povolit pokračování všech uvedených oprávnění.
# Context: consent_modal
extensions-ui-consent-modal-by = podle
# Context: consent_modal
extensions-ui-consent-modal-cancel = Zrušit
# Context: consent_modal
extensions-ui-consent-modal-disabling-removes-the-extension-and-its-local-data-re-enabling = Zakázání odstraní rozšíření a jeho místní data. Opětovná aktivace začíná znovu.
# Context: consent_modal
extensions-ui-consent-modal-enable = Umožnit
# Context: consent_modal
extensions-ui-consent-modal-enable-this-extension = Povolit toto rozšíření
# Context: consent_modal
extensions-ui-consent-modal-enable-this-theme = Povolit toto téma
# Context: consent_modal
extensions-ui-consent-modal-everything-it-may-touch-is-listed-below = Vše, čeho se může dotknout, je uvedeno níže.
# Context: consent_modal
extensions-ui-consent-modal-no-access-to-conversations-or-composer-text = Žádný přístup ke konverzacím ani k rozepsanému textu zprávy.
# Context: consent_modal
extensions-ui-consent-modal-reviewed = Zkontrolováno
# Context: consent_modal
extensions-ui-consent-modal-unreviewed = Nerecenzováno
# Context: consent_modal
extensions-ui-consent-modal-unreviewed-package-its-source-has-not-been-reviewed-for-the = Nezkontrolovaný balíček — jeho zdroj nebyl zkontrolován pro katalog.
# Context: consent_modal
extensions-ui-consent-modal-view-source = Zobrazit zdroj
extensions-ui-details-modal-author = Autor
extensions-ui-details-modal-capabilities = Oprávnění
extensions-ui-details-modal-disable = Zakázat rozšíření
extensions-ui-details-modal-license = Licence
extensions-ui-details-modal-no-capabilities = Nevyžaduje žádná oprávnění.
extensions-ui-details-modal-no-description = Bez popisu.
extensions-ui-details-modal-no-panel-actions = Toto rozšíření nemá žádná nastavení ani nástroje v panelu.
extensions-ui-details-modal-package-information-and-native-tools = Podrobnosti balíčku a nativní nastavení.
extensions-ui-details-modal-plugin-id = ID pluginu
extensions-ui-details-modal-review-enable = Zkontrolovat a povolit
extensions-ui-details-modal-retry-cleanup = Zopakovat vyčištění
extensions-ui-details-modal-version = Verze
extensions-ui-section-available = Dostupné
emoji-copy-markup = Kopírovat kód emoji
attachments-search-image-with = Hledat obrázek pomocí
extensions-ui-settings-title = Nastavení { $name }
extensions-ui-settings-open = Nastavení
extensions-ui-settings-loading = Načítání nastavení…
extensions-ui-settings-failed = Toto nastavení se nepodařilo načíst.
extensions-ui-settings-retry = Zkusit znovu
extensions-ui-settings-placement = Umístění
extensions-ui-consent-modal-allowed-count = Povoleno { $granted } z { $total }
extensions-ui-status-disabled = Nepovoleno
extensions-ui-details-modal-information = Informace
extensions-ui-details-modal-size = Velikost ke stažení
extensions-ui-details-modal-checksum = SHA-256
extensions-ui-details-modal-source = Zdrojový kód
extensions-ui-tag-appearance = Vzhled
extensions-ui-tag-voice = Hlas
extensions-ui-tag-messages = Zprávy
extensions-ui-tag-composer = Psaní zpráv
extensions-ui-tag-servers = Servery
extensions-ui-tag-friends = Přátelé
extensions-ui-tag-notifications = Oznámení
extensions-ui-tag-activity = Aktivita
extensions-ui-tag-network = Síť
extensions-ui-tag-menus = Nabídky
extensions-ui-tag-utility = Nástroje
# Context: preview_image
extensions-ui-preview-image-preview = Náhled
# Context: preview_image
extensions-ui-preview-image-view-preview = Zobrazit náhled
# Context: settings
extensions-ui-settings-no-extensions-yet = Zatím žádná rozšíření
# Context: settings
extensions-ui-settings-no-matches = Žádné zápasy
# Context: settings
extensions-ui-settings-no-themes-yet = Zatím žádná témata
# Context: settings
extensions-ui-settings-refresh-the-catalog-or-import-a-creator-s-package-to = Začněte obnovením katalogu nebo importem balíčku autora.
# Context: settings
extensions-ui-settings-try-a-different-name-or-creator = Zkuste jiné jméno nebo autora.
# Context: show_result
extensions-ui-show-result-apply-to-draft = Použít do konceptu
# Context: show_result
extensions-ui-show-result-close = Zavřít
# Context: show_result
extensions-ui-show-result-dismiss = Zavřít
# Context: show_result
extensions-ui-show-result-extension-error = Chyba rozšíření
# Context: show_result
extensions-ui-show-result-proposed-app-action = Navrhovaná akce aplikace
# Context: show_result
extensions-ui-show-result-proposed-composer-text = Navrhovaný text zprávy
# Context: show_result
extensions-ui-show-result-review-the-result-app-actions-and-draft-changes-need-your = Zkontrolujte výsledek. Akce v aplikaci a změny konceptů vyžadují váš souhlas.
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-back-to-theme-editor = Zpět k editoru témat
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-back-to-themes = Zpět k tématům
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-changes-are-not-saved-yet = Změny zatím nejsou uloženy
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-customize = Přizpůsobit
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-previewing-theme = Náhled tématu
# Context: theme_preview_bar
extensions-ui-theme-preview-bar-theme-preview = Náhled motivu
# Context: toolbar
extensions-ui-toolbar-checking-for-packages-and-updates = Kontrola balíčků a aktualizací
# Context: toolbar
extensions-ui-toolbar-clear-search = Vymazat vyhledávání
# Context: toolbar
extensions-ui-toolbar-import-theme = Importovat motiv…
# Context: toolbar
extensions-ui-toolbar-look-for-new-packages-and-updates-nothing-installs-on-its = Hledejte nové balíčky a aktualizace. Nic se neinstaluje samo.
# Context: toolbar
extensions-ui-toolbar-open-a-package-file-from-this-computer = Otevřete soubor balíčku z tohoto počítače.
# Context: toolbar
extensions-ui-toolbar-refresh-catalog = Aktualizovat katalog
# Context: toolbar
extensions-ui-toolbar-search-extensions = Vyhledat rozšíření
# Context: toolbar
extensions-ui-toolbar-search-themes = Vyhledat motivy
# Context: toolbar
extensions-ui-toolbar-working-on-your-last-action = Zpracovávám poslední akci

## crates/ui/src/fonts.rs
# Context: show
# Context: show
fonts-show-inter-default = Inter (výchozí)
# Context: show
fonts-show-interface-font = Písmo rozhraní
# Context: show
fonts-show-reset = Resetovat
fonts-show-search = Hledat nainstalovaná písma
fonts-show-loading = Načítání nainstalovaných písem…
fonts-show-no-match = Hledání neodpovídá žádné nainstalované písmo.
fonts-show-none-installed = V tomto systému nebyla nalezena žádná nainstalovaná písma.
# Context: show
fonts-show-ttf-or-otf-up-to-32-mib-saved-on-this = Písma nainstalovaná v tomto zařízení, až 32 MiB. Kopie se uloží pro Serein. Kód si zachovává jednoprostorové písmo.
# Context: show
fonts-show-typography = Typografie

## crates/ui/src/forum.rs
# Context: archive_footer
forum-archive-footer-archived-posts-need-a-connected-session-with-history-access = Archivované příspěvky potřebují připojenou relaci s přístupem k historii.
# Context: archive_footer
forum-archive-footer-load-archived-posts = Načíst archivované příspěvky
# Context: archive_footer
forum-archive-footer-loading-archived-posts = Načítání archivovaných příspěvků…
# Context: archive_footer
forum-archive-footer-no-older-archived-posts-reported = Nebyly hlášeny žádné starší archivované příspěvky.
# Context: archive_footer
forum-archive-footer-older-archived-posts = Starší archivované příspěvky
# Context: archive_footer
forum-archive-footer-retry = Zkuste to znovu
# Context: composer
forum-composer-add-images-or-files-up-to-10-files-and-1-gb = Přidejte obrázky nebo soubory. Až 10 souborů a celkem 1 GB; limity účtu mohou být nižší.
# Context: composer
forum-composer-add-images-to-this-post = Přidejte obrázky k tomuto příspěvku
# Context: composer
forum-composer-attaching-files-is-unavailable-in-this-forum = Přikládání souborů není v tomto fóru dostupné.
# Context: composer
forum-composer-discard-this-post = Zahoďte tento příspěvek
# Context: composer
forum-composer-enter-a-message = Zadejte zprávu...
# Context: composer
forum-composer-post = Zveřejnit
# Context: composer
forum-composer-posting = Odesílání…
# Context: composer
forum-composer-title = Titul
# Context: describe
forum-describe-archived = , archivováno
# Context: describe
forum-describe-replies = odpovědi
# Context: describe
forum-describe-unknown = neznámý
# Context: describe
forum-describe-unread = , nepřečteno
# Context: latest_row
forum-latest-row-attachment-or-non-text-message = Příloha nebo netextová zpráva
# Context: latest_row
forum-latest-row-latest-message-unavailable = Poslední zpráva není k dispozici
# Context: post_tags
forum-post-tags-a-post-can-carry-up-to-5-tags = Příspěvek může nést až 5 štítků.
# Context: post_tags
forum-post-tags-add-tag = Přidat značku
# Context: post_tags
forum-post-tags-add-tags = Přidejte značky
# Context: post_tags
forum-post-tags-only-moderators-can-apply-this-tag = Tuto značku mohou použít pouze moderátoři.
# Context: post_tags
forum-post-tags-remove-tag = Odebrat značku
# Context: post_tags
forum-post-tags-select-tags = Vyberte Značky
# Context: post_tags
forum-post-tags-this-forum-requires-a-tag = Toto fórum vyžaduje značku
# Context: post_tags
forum-post-tags-up-to = až do
# Context: posts_footer
forum-posts-footer-load-more-posts = Načíst další příspěvky
# Context: posts_footer
forum-posts-footer-loading-posts = Načítání příspěvků…
# Context: posts_footer
forum-posts-footer-retry = Zkuste to znovu

## crates/ui/src/forum_settings.rs
# Context: chooser
forum-settings-chooser-no-emoji-match = Žádná shoda emodži
# Context: chooser
forum-settings-chooser-search-emoji = Hledat emotikony
# Context: chooser
forum-settings-chooser-server-emoji = emotikony serveru
# Context: chooser
forum-settings-chooser-then-standard-emoji = pak standardní emotikony
# Context: chooser
forum-settings-chooser-this-server = Tento server
# Context: module
forum-settings-module-1-hour = 1 hodina
# Context: module
forum-settings-module-1-minute = 1 minuta
# Context: module
forum-settings-module-10-minutes = 10 minut
# Context: module
forum-settings-module-10-seconds = 10 sekund
# Context: module
forum-settings-module-15-minutes = 15 minut
# Context: module
forum-settings-module-15-seconds = 15 sekund
# Context: module
forum-settings-module-2-hours = 2 hodiny
# Context: module
forum-settings-module-2-minutes = 2 minuty
# Context: module
forum-settings-module-30-minutes = 30 minut
# Context: module
forum-settings-module-30-seconds = 30 sekund
# Context: module
forum-settings-module-5-minutes = 5 minut
# Context: module
forum-settings-module-5-seconds = 5 sekund
# Context: module
forum-settings-module-6-hours = 6 hodin
# Context: module
forum-settings-module-off = Vypnuto
# Context: show
forum-settings-show-age-restricted-channel = Kanál s věkovým omezením
# Context: show
forum-settings-show-channel-content-is-always-visible = Obsah kanálu je vždy viditelný.
# Context: show
forum-settings-show-content-visibility = Viditelnost obsahu
# Context: show
forum-settings-show-creation-time = Čas vytvoření
# Context: show
forum-settings-show-default = Výchozí
# Context: show
forum-settings-show-default-layout = Výchozí rozložení
# Context: show
forum-settings-show-default-reaction = Výchozí reakce
# Context: show
forum-settings-show-gallery-view = Zobrazení galerie
# Context: show
forum-settings-show-help-people-organize-their-posts-into-subcategories-by-creating-a = Pomozte lidem uspořádat jejich příspěvky do podkategorií vytvořením značky.
# Context: show
forum-settings-show-hide-after-inactivity = Skrýt po nečinnosti
# Context: show
forum-settings-show-let-everyone-know-how-to-use-this-channel = Dejte všem vědět, jak používat tento kanál!
# Context: show
forum-settings-show-list-view = Zobrazení seznamu
# Context: show
forum-settings-show-match-all = Srovnat vše
# Context: show
forum-settings-show-match-some = Shoda s některými
# Context: show
forum-settings-show-members-will-be-limited-to-one-message-per-this-interval = Členové budou omezeni na jednu zprávu v tomto intervalu pro jakékoli nové příspěvky, pokud nemají povolení Obejít pomalý režim.
# Context: show
forum-settings-show-members-will-be-restricted-to-creating-one-post-per-this = Členové budou omezeni na vytvoření jednoho příspěvku v tomto intervalu, pokud nemají oprávnění Obejít pomalý režim.
# Context: show
forum-settings-show-messages = Zprávy
# Context: show
forum-settings-show-new-posts-stop-showing-in-the-channel-list-after-this = Nové příspěvky se po této dlouhé době bez aktivity přestanou zobrazovat v seznamu kanálů.
# Context: show
forum-settings-show-pick-a-default-emoji-that-your-members-will-use-to = Vyberte výchozí emotikon, který vaši členové použijí k reakci na příspěvek z tohoto kanálu.
# Context: show
forum-settings-show-post-guidelines = Publikovat pokyny
# Context: show
forum-settings-show-posts = Příspěvky
# Context: show
forum-settings-show-recent-activity = Nedávná aktivita
# Context: show
forum-settings-show-remove = Odstranit
# Context: show
forum-settings-show-require-people-to-select-tags-when-posting = Vyžadovat, aby lidé při zveřejňování vybrali štítky
# Context: show
forum-settings-show-set-the-default-layout-view-to-a-media-focused-gallery = Nastavte výchozí zobrazení rozvržení na galerii zaměřenou na média nebo na seznam zaměřený na text. Členové budou stále moci mezi těmito možnostmi přepínat.
# Context: show
forum-settings-show-set-the-default-sort-order-for-new-posts-members-will = Nastavte výchozí pořadí řazení pro nové příspěvky. Členové budou stále moci mezi těmito možnostmi přepínat.
# Context: show
forum-settings-show-set-the-default-tag-matching-behaviour-members-will-still-be = Nastavte výchozí chování při přiřazování značek. Členové budou stále moci mezi těmito možnostmi přepínat.
# Context: show
forum-settings-show-slowmode = Pomalý režim
# Context: show
forum-settings-show-sort-order = Pořadí řazení
# Context: show
forum-settings-show-tag-matching = Shoda značek
# Context: show
forum-settings-show-tags = Tagy
# Context: show
forum-settings-show-users-will-need-to-confirm-they-are-of-over-the = Uživatelé budou muset potvrdit, že dosáhli zákonného věku, aby mohli sledovat obsah tohoto kanálu. Kanály s věkovým omezením jsou vyňaty z filtru explicitního obsahu.
# Context: slowmode
forum-settings-slowmode-forum-settings-slowmode-seconds = Nastavení fóra pomalé sekundy
# Context: slowmode
forum-settings-slowmode-seconds = sekundy
# Context: tag_editor
forum-settings-tag-editor-add-tag = Přidat značku
# Context: tag_editor
forum-settings-tag-editor-cancel = Zrušit
# Context: tag_editor
forum-settings-tag-editor-create-tag = Vytvořit značku
# Context: tag_editor
forum-settings-tag-editor-edit-tag = Upravit značku
# Context: tag_editor
forum-settings-tag-editor-emoji = Emoji
# Context: tag_editor
forum-settings-tag-editor-members-with-manage-threads-can-still-use-it = Členové se správou vláken jej mohou stále používat.
# Context: tag_editor
forum-settings-tag-editor-only-allow-moderators-to-apply-this-tag = Povolit použití této značky pouze moderátorům
# Context: tag_editor
forum-settings-tag-editor-preview = Náhled
# Context: tag_editor
forum-settings-tag-editor-question = Otázka
# Context: tag_editor
forum-settings-tag-editor-remove-emoji = Odebrat emotikony
# Context: tag_editor
forum-settings-tag-editor-save-tag = Uložit značku
# Context: tag_editor
forum-settings-tag-editor-tag-name = Název značky
# Context: tags
forum-settings-tags-a-forum-can-offer-up-to-20-tags = Fórum může nabízet až 20 značek.
# Context: tags
forum-settings-tags-create-tag = Vytvořit značku
# Context: tags
forum-settings-tags-delete-tag = Smazat značku
# Context: tags
forum-settings-tags-edit-tag = Upravit značku
# Context: tags
forum-settings-tags-moderators-only = Pouze moderátoři

## crates/ui/src/forum.rs
# Context: show
forum-show-no-loaded-post-carries-the-selected-tags-load-more-or = Žádný načtený příspěvek nenese vybrané značky; naplňte více nebo vyčistěte filtr.
# Context: show
forum-show-no-posts-loaded = Nebyly načteny žádné příspěvky
# Context: show
forum-show-no-posts-match = Žádné příspěvky neodpovídají
# Context: show
forum-show-nothing-is-posted-here-yet-archived-posts-load-on-request = Zatím zde není nic zveřejněno; archivované příspěvky načíst na vyžádání.
# Context: show
forum-show-press-enter-to-start-a-post-with-this-title = Stisknutím klávesy Enter zahájíte příspěvek s tímto názvem.
# Context: sort_label
forum-sort-label-creation-date = Datum vytvoření
# Context: sort_label
forum-sort-label-recent-activity = Nedávná aktivita
# Context: sort_menu
forum-sort-menu-gallery = Galerie
# Context: sort_menu
forum-sort-menu-gallery-2 = galerie
# Context: sort_menu
forum-sort-menu-list = Seznam
# Context: sort_menu
forum-sort-menu-list-2 = seznam
# Context: sort_menu
forum-sort-menu-sort-by = Seřadit podle
# Context: sort_menu
forum-sort-menu-sort-view = Seřadit a zobrazit
# Context: sort_menu
forum-sort-menu-sorted-by = Seřazeno podle
# Context: sort_menu
forum-sort-menu-view = pohled
# Context: sort_menu
forum-sort-menu-view-as = Zobrazit jako
# Context: stats_row
forum-stats-row-archived = Archivováno
# Context: stats_row
forum-stats-row-new = Nový
# Context: tag_filter
forum-tag-filter-all = Vše
# Context: tag_filter
forum-tag-filter-clear-all = Vymazat vše
# Context: tag_filter
forum-tag-filter-match = Zápas
# Context: tag_filter
forum-tag-filter-more-tags = Více značek
# Context: tag_filter
forum-tag-filter-select-tags = Vyberte Značky
# Context: tag_filter
forum-tag-filter-show-only-posts-with-every-selected-tag = Zobrazit pouze příspěvky s každým vybraným štítkem
# Context: tag_filter
forum-tag-filter-show-posts-with-any-selected-tag = Zobrazit příspěvky s libovolnou vybranou značkou
# Context: tag_filter
forum-tag-filter-some = Nějaký
# Context: toolbar
forum-toolbar-new-post = Nový příspěvek
# Context: toolbar
forum-toolbar-posting-requires-a-connected-session-with-permission-to-send-here = Zveřejňování vyžaduje připojenou relaci s oprávněním k odeslání sem.
# Context: toolbar
forum-toolbar-search-or-create-a-post = Hledat nebo vytvořit příspěvek…

## crates/ui/src/forwarding.rs
# Context: show
forwarding-show-a-message-failed-check-the-destination = Zprávu se nepodařilo odeslat — zkontrolujte cíl
# Context: show
forwarding-show-add-an-optional-message = Přidat volitelnou zprávu…
# Context: show
forwarding-show-attachment-or-embedded-content = Příloha nebo vložený obsah
# Context: show
forwarding-show-cancel = Zrušit
# Context: show
forwarding-show-conversation = Konverzace
# Context: show
forwarding-show-destinations-selected = vybraných cílů
# Context: show
forwarding-show-direct-messages = Přímé zprávy
# Context: show
forwarding-show-done = Hotovo
# Context: show
forwarding-show-forward-to = Předat dál
# Context: show
forwarding-show-no-matching-destinations = Žádné odpovídající destinace
# Context: show
forwarding-show-outcome-unknown-check-the-destination-before-resending = Výsledek není známý — před opětovným odesláním zkontrolujte cíl
# Context: show
forwarding-show-search = Vyhledávání
# Context: show
forwarding-show-select-where-you-want-to-share-this-message = Vyberte, kde chcete tuto zprávu sdílet.
# Context: show
forwarding-show-send = Poslat
# Context: show
forwarding-show-sending = Odesílání…
# Context: show
forwarding-show-sent = Odesláno
# Context: show
forwarding-show-source-message-is-no-longer-available = Zdrojová zpráva již není dostupná

## crates/ui/src/friends.rs
# Context: add_friend_page
friends-add-friend-page-offline-demo-actions-are-simulated = Offline demo · akce jsou simulovány.
# Context: search
friends-search-clear-search = Vymazat vyhledávání

## crates/ui/src/group_menu.rs
# Context: dropdown
group-menu-dropdown-group-menu = Skupinové menu
# Context: frame
group-menu-frame-synthetic-group = Syntetická skupina
# Context: menu
group-menu-menu-edit-group = Upravit skupinu
# Context: menu
group-menu-menu-group-actions-unavailable-while-disconnected-or-busy = Skupinové akce nejsou dostupné, když jste odpojeni nebo zaneprázdněni.
# Context: menu
group-menu-menu-leave-group = Opustit skupinu
# Context: menu
group-menu-menu-mute-conversation = Ztlumit konverzaci
# Context: menu
# Context: menu
group-menu-menu-pin-dm = Připnout soukromou zprávu
# Context: menu
# Context: menu
group-menu-menu-unmute-conversation = Zrušit ztlumení konverzace
# Context: menu
group-menu-menu-unpin-dm = Odepnout soukromou zprávu
# Context: show
group-menu-show-cancel = Zrušit
# Context: show
group-menu-show-change-group-icon = Změnit ikonu skupiny
# Context: show
group-menu-show-choosing-image = Výběr obrázku…
# Context: show
group-menu-show-edit-group = Upravit skupinu
# Context: show
group-menu-show-give-this-group-a-name-and-an-icon-everyone-will = Dejte této skupině název a ikonu, kterou každý pozná.
# Context: show
group-menu-show-group-name = Název skupiny
# Context: show
group-menu-show-leave-group = Opustit skupinu?
# Context: show
group-menu-show-offline-preview-no-group-changes = Offline náhled · žádné změny skupiny
# Context: show
group-menu-show-remove-icon = Odebrat ikonu
# Context: show
group-menu-show-you-will-need-an-invitation-to-rejoin = K opětovnému připojení budete potřebovat pozvánku

## crates/ui/src/guild_folders.rs
# Context: server_folders
guild-folders-server-folders-cancel = Zrušit
# Context: server_folders
guild-folders-server-folders-collapsed = se zhroutil
# Context: server_folders
guild-folders-server-folders-colour = Barva
# Context: server_folders
guild-folders-server-folders-expanded = rozšířený
# Context: server_folders
guild-folders-server-folders-folder-name = Název složky
# Context: server_folders
guild-folders-server-folders-folder-name-and-color = Název složky a barva…
# Context: server_folders
guild-folders-server-folders-folder-settings = Nastavení složky
# Context: server_folders
guild-folders-server-folders-group-with-server = Skupina se serverem
# Context: server_folders
guild-folders-server-folders-move-down = Posuňte se dolů
# Context: server_folders
guild-folders-server-folders-move-outside-folders = Přesunout mimo složky
# Context: server_folders
guild-folders-server-folders-move-up = Posuňte se nahoru
# Context: server_folders
guild-folders-server-folders-name-this-folder-and-pick-the-colour-shown-on-the = Pojmenujte tuto složku a vyberte barvu zobrazenou na liště serveru.
# Context: server_folders
guild-folders-server-folders-refresh-folders-from-discord = Obnovte složky z Discordu
# Context: server_folders
guild-folders-server-folders-retry = Zkuste to znovu
# Context: server_folders
guild-folders-server-folders-save = Uložit
# Context: server_folders
guild-folders-server-folders-servers = servery
# Context: server_folders
guild-folders-server-folders-sync = Synchronizovat…
# Context: server_folders
guild-folders-server-folders-syncing-server-folders-with-discord = Synchronizace složek serveru pomocí aplikace Discord
# Context: server_folders
guild-folders-server-folders-ungroup-servers = Oddělit servery

## crates/ui/src/invites.rs
# Context: show
invites-show-accepted = Přijato
# Context: show
invites-show-fetching-server-details = Načítání podrobností o serveru…
# Context: show
invites-show-go-to-server = Přejít na server
# Context: show
invites-show-invite-expired-or-invalid = Platnost pozvánky vypršela nebo je neplatná
# Context: show
invites-show-invite-unavailable = Pozvánka není k dispozici
# Context: show
invites-show-join = Připojte se
invites-show-join-voice = Připojit se k hlasu
invites-show-no-one-in-voice = V hlasovém kanálu teď nikdo není
invites-show-in-voice = V hlasovém kanálu: { $count }
invites-show-members-see-voice = Kdo je v hlasovém kanálu, vidí jen členové serveru
invites-show-established = Založeno { $date }
# Context: show
invites-show-joining = Připojování…
# Context: show
invites-show-loading = Načítání…
# Context: show
invites-show-preview-unavailable-offline = Náhled není k dispozici offline
# Context: show
invites-show-server-preview = Náhled serveru
# Context: show
invites-show-this-invite-may-have-expired = Platnost této pozvánky možná vypršela
# Context: show
invites-show-verification-required = Vyžaduje se ověření
# Context: show
invites-show-verify = Ověřte
# Context: show
invites-show-you-re-a-member-of = Jste členem
# Context: show
invites-show-you-ve-been-invited-to-join-a-server = Byli jste pozváni, abyste se připojili k serveru

## crates/ui/src/join_server.rs
# Context: audience
join-server-audience-back = Zpět
# Context: audience
join-server-audience-for-a-club-or-community = Pro klub nebo komunitu
# Context: audience
join-server-audience-for-me-and-my-friends = Pro mě a mé přátele
# Context: audience
join-server-audience-for-now = zatím.
# Context: audience
join-server-audience-not-sure = Nejste si jisti?
# Context: body
join-server-body-checking-invite = Kontrola pozvánky…
# Context: body
join-server-body-choose-join-server-to-confirm = Potvrďte volbu Připojit k serveru.
# Context: body
join-server-body-don-t-have-an-invite = Nemáte pozvánku?
# Context: body
join-server-body-explore-discoverable-communities-in-discord = Prozkoumejte objevitelné komunity v Discordu ↗
# Context: body
join-server-body-fetching-server-details = Načítání podrobností o serveru…
# Context: body
join-server-body-htkzmak-discord-gg-htkzmak-discord-gg-wumpus-friends = hTKzmak · discord.gg/hTKzmak · discord.gg/wumpus-friends
# Context: body
join-server-body-invite-link = Odkaz na pozvánku
# Context: body
join-server-body-invites-look-like = Pozvánky vypadají jako
# Context: body
join-server-body-review-this-server-then-choose-join-server = Zkontrolujte tento server a poté zvolte Připojit se k serveru.
# Context: body
join-server-body-you-are-already-a-member = Již jste členem.
# Context: body
join-server-body-you-are-already-a-member-of-this-server = Již jste členem tohoto serveru.
# Context: choose
join-server-choose-create-my-own = Vytvořit vlastní
# Context: choose
join-server-choose-have-an-invite-already = Už máte pozvánku?
# Context: choose
join-server-choose-join-a-server = Připojte se k serveru
# Context: choose
join-server-choose-offline-preview-creating-and-joining-servers-are-disabled = Offline náhled – vytváření a připojování k serverům je zakázáno.
# Context: customize
join-server-customize-back = Zpět
# Context: customize
join-server-customize-change-server-icon = Změnit ikonu serveru
# Context: customize
join-server-customize-create = Vytvořit
# Context: customize
join-server-customize-my-server = Můj server
# Context: customize
join-server-customize-offline-preview-creation-is-disabled = Offline náhled – vytváření je zakázáno.
# Context: customize
join-server-customize-please-wait = Čekejte prosím...
# Context: customize
join-server-customize-server-created-waiting-for-discord-to-add-it-to-your = Server vytvořen. Čeká se, až ho Discord přidá do seznamu serverů.
# Context: customize
join-server-customize-server-name = Název serveru
# Context: customize
join-server-customize-upload-server-icon = Nahrát ikonu serveru
# Context: show_join
join-server-show-join-back = Zpět
# Context: show_join
join-server-show-join-cancel = Zrušit
# Context: show_join
join-server-show-join-enter-an-invite-below-to-join-an-existing-server = Níže zadejte pozvánku a připojte se k existujícímu serveru.
# Context: show_join
join-server-show-join-join-a-server = Připojte se k serveru
# Context: body
join-server-status-invite-accepted = Pozvánka přijata. Čekání na přístup k serveru.
# Context: body
join-server-status-offline-preview = Offline náhled — připojení k serverům je zakázáno.

## crates/ui/src/keybinds.rs
# Context: custom_row
keybinds-custom-row-remove = Odebrat
# Context: custom_section
keybinds-custom-section-add-binding = Přidat zkratku
# Context: custom_section
keybinds-custom-section-add-extra-shortcuts-for-any-action-each-key-or-mouse-button-combination-can-only-be-used-once = Přidejte další zkratky pro libovolnou akci. Každou kombinaci klávesy nebo tlačítka myši lze použít jen jednou.
# Context: custom_section
keybinds-custom-section-custom-bindings = Vlastní zkratky
# Context: row
keybinds-row-global = GLOBÁLNÍ
keybinds-side-modifier-needs-global = Chcete-li použít tuto klávesu, zapněte Povolit globální klávesové zkratky.
# Context: row
keybinds-row-reset = Resetovat
# Context: show_voice
keybinds-show-voice-enable-global-keybinds = Povolit globální klávesové zkratky
# Context: show_voice
keybinds-show-voice-use-voice-shortcuts-while-another-app-is-focused-when-off = Používejte hlasové zkratky, když je zaměřena jiná aplikace. Když je vypnuto, zkratky fungují pouze při zaostření Serein.

## crates/ui/src/lib.rs
# Context: account_card
lib-account-card-dnd = dnd
# Context: account_card
lib-account-card-idle = líný
# Context: account_card
lib-account-card-online = online
# Context: composer
lib-composer-message-deleted-the-unchanged-edit-was-closed = Zpráva smazána. Nezměněná úprava byla uzavřena.
# Context: debug_forward_check
lib-debug-forward-check-forward-message = Přeposlat zprávu
# Context: ime_updates_text
lib-ime-updates-text-attach-files = Připojit soubory
# Context: ime_updates_text
lib-ime-updates-text-attaching-files-is-unavailable-here-remove-the-attachment-to-send = Přikládání souborů zde není dostupné. Chcete-li odeslat pouze text, odeberte přílohu.
# Context: ime_updates_text
lib-ime-updates-text-attachments-unavailable-right-now = Přílohy jsou momentálně nedostupné
# Context: ime_updates_text
lib-ime-updates-text-cancel-edit = Zrušit úpravu
# Context: ime_updates_text
lib-ime-updates-text-cancel-reply = Zrušit odpověď
# Context: ime_updates_text
lib-ime-updates-text-choose-drop-or-paste-files-ctrl-cmd-option-v-up = Vyberte, přetáhněte nebo vložte soubory (Ctrl/Cmd/Option+V). Až 10 souborů a celkem 1 GB; limity účtu mohou být nižší. Odeslat spustí nahrávání.
# Context: ime_updates_text
lib-ime-updates-text-clear-this-draft = Vymazat tento koncept
# Context: ime_updates_text
lib-ime-updates-text-copy-edit-text = Kopírovat upravit text
# Context: ime_updates_text
lib-ime-updates-text-create-a-poll = Vytvořit anketu
# Context: ime_updates_text
lib-ime-updates-text-draft-budget-full-clear-an-existing-draft-to-continue = Návrh rozpočtu je plný. Chcete-li pokračovat, vymažte existující koncept.
# Context: ime_updates_text
lib-ime-updates-text-drop-files-to-attach = Přetáhněte soubory, které chcete připojit
# Context: ime_updates_text
lib-ime-updates-text-editing-message = Úprava zprávy
# Context: ime_updates_text
lib-ime-updates-text-editing-this-message-is-unavailable-your-text-is-kept-until = Úprava této zprávy není dostupná. Váš text je uložen, dokud jej nezrušíte.
# Context: ime_updates_text
lib-ime-updates-text-message-unavailable-unsent-edit = Zpráva není k dispozici · neodeslaná úprava
# Context: ime_updates_text
lib-ime-updates-text-replying-to = Odpovídání na
# Context: ime_updates_text
lib-ime-updates-text-return-to-an-available-conversation-after-the-current-operation-finishes = Po dokončení aktuální operace se vraťte k dostupné konverzaci
# Context: ime_updates_text
lib-ime-updates-text-save-edit = Uložit úpravu
# Context: ime_updates_text
lib-ime-updates-text-save-requested-check-the-connection-before-retrying = · Požadováno uložení, před dalším pokusem zkontrolujte připojení
# Context: ime_updates_text
lib-ime-updates-text-send-command = Odeslat příkaz
# Context: ime_updates_text
lib-ime-updates-text-send-message = Odeslat zprávu
# Context: ime_updates_text
lib-ime-updates-text-sending-messages-is-unavailable-in-this-conversation-your-draft-is = Odesílání zpráv je v této konverzaci nedostupné. Váš koncept je zachován.
# Context: ime_updates_text
lib-ime-updates-text-the-original-message-was-deleted = Původní zpráva byla smazána
# Context: ime_updates_text
lib-ime-updates-text-up-to-10-files-1-gb-max-account-limit-applies = Až 10 souborů · 1 GB max. · Platí limit účtu
# Context: ime_updates_text
lib-ime-updates-text-view-original = Zobrazit originál
# Context: ime_updates_text
lib-ime-updates-text-wait-for-readable-current-message-history = Počkejte na čitelnou aktuální historii zpráv
# Context: mention_switch
lib-mention-switch-ping-the-original-author = Ping na původního autora
# Context: title_bar
lib-title-bar-offline-preview = OFFLINE NÁHLED
# Context: title_bar
lib-title-bar-sign-in-again = Znovu se přihlaste
# Context: title_bar
lib-title-bar-synthetic-data-no-network-or-local-storage = Syntetická data · žádná síť ani místní úložiště

## apps/desktop/src/main.rs
# Context: restoring
main-restoring-checking-your-saved-login = Kontrola uložených přihlašovacích údajů
# Context: restoring
main-restoring-connecting-to-discord = Připojování k Discordu
# Context: restoring_screen
main-restoring-screen-serein = Serein
# Context: restoring_screen
main-restoring-screen-use-a-different-account = Použijte jiný účet
# Context: restoring_screen
main-restoring-screen-welcome-back = Vítejte zpět
# Context: sign_in_accounts
main-sign-in-accounts-saved-accounts = Uložené účty
# Context: sign_in_disclosures
main-sign-in-disclosures-about-serein = O Serein
# Context: sign_in_disclosures
main-sign-in-disclosures-connect-with-this-token = Spojte se s tímto tokenem
# Context: sign_in_disclosures
main-sign-in-disclosures-forget-saved-login = Zapomeňte uložené přihlašovací údaje
# Context: sign_in_disclosures
main-sign-in-disclosures-session-token = Token relace
# Context: sign_in_header
main-sign-in-header-continue-with-a-saved-account-or-sign-in-with-another = Pokračujte s uloženým účtem nebo se přihlaste pomocí jiného.
# Context: sign_in_header
main-sign-in-header-sign-in-with-your-discord-account-to-get-started = Chcete-li začít, přihlaste se pomocí svého účtu Discord.
# Context: sign_in_header
main-sign-in-header-welcome-back = Vítejte zpět
# Context: sign_in_header
main-sign-in-header-welcome-to-serein = Vítejte v destinaci Serein
# Context: sign_in_preview
main-sign-in-status-copy-failure-details = Kopírovat podrobnosti o chybě
main-sign-in-preview-explore-the-offline-preview = Prozkoumejte offline náhled
# Context: sign_in_preview
main-sign-in-preview-sample-conversations-no-discord-connection = Ukázkové rozhovory. Žádné připojení Discord.
# Context: sign_in_screen
main-sign-in-screen-independent-and-open-source-not-affiliated-with-discord = Nezávislý a otevřený zdroj. Není spojen s Discordem.
# Context: sign_in_screen
main-sign-in-screen-serein = Serein
# Context: ui
main-ui-cancel = Zrušit
# Context: ui
main-ui-discord-com-temporary-login-window-passwords-and-2fa-never-leave = discord.com · dočasné přihlašovací okno · hesla a 2FA nikdy neopustí stránku
# Context: ui
main-ui-loading-discord-com = Načítání discord.com…
# Context: ui
main-ui-sign-in-to-discord = Přihlaste se do Discordu

## crates/ui/src/local_time.rs
# The full date shown when hovering a message time. The weekday is numbered from Sunday = 0.
# Each language owns its word order and connector words, and the month form that fits
# inside a full date (for example the Russian genitive).
date-weekday-long =
    { $count ->
        [0] Neděle
        [1] Pondělí
        [2] Úterý
        [3] Středa
        [4] Čtvrtek
        [5] Pátek
       *[6] Sobota
    }
date-month-long =
    { $count ->
        [1] ledna
        [2] února
        [3] března
        [4] dubna
        [5] května
        [6] června
        [7] července
        [8] srpna
        [9] září
        [10] října
        [11] listopadu
       *[12] prosince
    }
date-full-month-first = { $weekday } { $day }. { $month } { $year } v { $time }
date-full-day-first = { $weekday } { $day }. { $month } { $year } v { $time }
date-full-year-first = { $weekday } { $day }. { $month } { $year } v { $time }

## crates/ui/src/markdown.rs
# Context: confirm_external_link
markdown-confirm-external-link-cancel = Zrušit
# Context: confirm_external_link
markdown-confirm-external-link-open-external-link = Otevřít externí odkaz?
markdown-confirm-external-link-never-ask = Příště se neptat
# Context: confirm_external_link
markdown-confirm-external-link-open-in-browser = Otevřít v prohlížeči
# Context: confirm_external_link
markdown-confirm-external-link-only-the-start-fits = Do odkazu se vejde jen začátek této zprávy; zbytek se neodešle. Cíl se otevře ve výchozím prohlížeči.
# Context: confirm_external_link
markdown-confirm-external-link-this-destination-opens-in-your-default-browser = Tento cíl se otevře ve vašem výchozím prohlížeči.
# Context: show_emoji
markdown-show-emoji-copy-emoji = Kopírovat emotikony
# Context: show_run
markdown-show-run-channel-unavailable-or-unsupported-in-this-session = Kanál není v této relaci dostupný nebo není podporován
# Context: show_run
markdown-show-run-load-channel = Načíst kanál
# Context: show_run
markdown-show-run-open-channel = Otevřete kanál
# Context: show_run
markdown-show-run-open-user-profile = Otevřete uživatelský profil
# Context: show_run
markdown-show-run-reveal-spoiler = Odhalit spoiler
# Context: show_run

## crates/ui/src/mentions.rs
# Context: show
mentions-show-choose-tab-enter-insert-esc = ↑↓ zvolte · Tab/Enter vložit · Esc

## crates/ui/src/timeline.rs
# Context: message_actions
message-menu-copy = Kopírovat text

## crates/ui/src/messaging_permissions.rs
# Context: heading
messaging-permissions-heading-connected-games = Zprávy v propojených hrách
# Context: heading
messaging-permissions-heading-direct-messages = Oprávnění soukromých zpráv
# Context: heading
messaging-permissions-heading-friend-requests = Oprávnění žádostí o přátelství
# Context: heading
messaging-permissions-heading-spam = Filtry spamu
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-all-servers = Všechny servery
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-allow-friend-requests-from = Povolit žádosti o přátelství od
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-automatically-filter-suspected-spam-messages = Automaticky filtrovat podezřelé spamové zprávy
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-changes-apply-to-all-current-servers-and-set-the-default = Změny se použijí pro všechny aktuální servery a nastaví výchozí hodnotu pro nově připojené servery.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-changes-apply-to-this-server-only = Změny se týkají pouze tohoto serveru.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-control-who-can-send-you-friend-requests-and-how-they = Určete, kdo vám může posílat žádosti o přátelství a jak se zobrazují.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-discord-can-filter-out-some-messages-that-contain-spam-these = Discord dokáže odfiltrovat některé zprávy, které obsahují spam. Tyto zprávy jdou do vaší spamové schránky.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-loading-your-preferences = Načítání předvoleb…
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-read-and-respond-to-dms-directly-from-in-game-chats = Čtěte a odpovídejte na DM přímo z chatů ve hře.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-saving = Ukládání…
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-server = Server
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-settings-for-games-that-use-discord-to-power-their-social = Nastavení pro hry, které používají Discord k posílení jejich sociálních zážitků.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-show-direct-messages-in-games = Zobrazovat přímé zprávy ve hrách
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-some-servers-have-different-preferences-choose-a-server-to-review = Některé servery mají jiné preference. Vyberte server a zkontrolujte jeho nastavení.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-there-are-too-many-servers-to-update-together-choose-an = Existuje příliš mnoho serverů na aktualizaci společně. Vyberte individuální server.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-try-again = Zkuste to znovu
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-your-account-uses-a-custom-in-game-dm-setting-select = Váš účet používá vlastní nastavení DM ve hře. Vyberte možnost, kterou chcete nahradit.
# Context: messaging_permissions_settings
messaging-permissions-messaging-permissions-settings-your-account-uses-a-custom-spam-filter-setting-select-an = Váš účet používá vlastní nastavení filtru spamu. Vyberte možnost, kterou chcete nahradit.

## crates/ui/src/notification_settings.rs
# Context: notification_settings
notification-settings-notification-settings-adjusts-the-volume-of-all-notification-sounds-and-ringtones = Upravuje hlasitost všech zvuků upozornění a vyzváněcích tónů.
# Context: notification_settings
notification-settings-notification-settings-app-icon-badges-are-not-available-on-this-platform-yet = Odznaky ikon aplikací zatím nejsou na této platformě dostupné.
# Context: notification_settings
notification-settings-notification-settings-disable-all-notification-sounds = Zakázat všechny zvuky upozornění
# Context: notification_settings
notification-settings-notification-settings-disables-notification-sounds-your-individual-sound-preferences-are-saved = Vypne zvuky upozornění. Vaše individuální předvolby zvuku se uloží a obnoví, když toto vypnete.
# Context: notification_settings
notification-settings-notification-settings-enable-desktop-notifications = Povolit upozornění na ploše
# Context: notification_settings
notification-settings-notification-settings-enable-unread-message-badge = Povolit odznak nepřečtené zprávy
# Context: notification_settings
notification-settings-notification-settings-for-per-channel-or-per-server-notifications-right-click-the = Pro upozornění na kanál nebo server klikněte pravým tlačítkem na kanál nebo server a vyberte Nastavení upozornění.
# Context: notification_settings
notification-settings-notification-settings-preview-sound = Náhled zvuku
# Context: notification_settings
notification-settings-notification-settings-push-to-talk-activate = Aktivace push to talk
# Context: notification_settings
notification-settings-notification-settings-push-to-talk-deactivate = Deaktivace push to talk
# Context: notification_settings
notification-settings-notification-settings-shows-a-red-badge-on-the-app-icon-when-you = Když máte nepřečtené zprávy, zobrazí na ikoně aplikace červený odznak.
# Context: notification_settings
notification-settings-notification-settings-sound-volume = Hlasitost zvuku
# Context: label
notification-settings-tab-badges = Odznaky
# Context: label
notification-settings-tab-overview = Přehled
# Context: label
notification-settings-tab-sounds = Zvuky

## crates/ui/src/notifications.rs
# Context: notification_rail
notifications-notification-rail-add-a-server = Přidat server
# Context: notification_rail
notifications-notification-rail-in-a-call = , v hovoru
# Context: notification_rail
notifications-notification-rail-notifications = oznámení
# Context: notification_rail
notifications-notification-rail-open = Otevřít
# Context: notification_rail
notifications-notification-rail-unread = , nepřečteno

## crates/ui/src/pending.rs
# Context: show
pending-show-check-the-conversation-before-sending-again = Před dalším odesláním konverzaci zkontrolujte.
# Context: show
pending-show-dismiss = Zavřít
# Context: show
pending-show-restore-to-composer = Obnovit do editoru zprávy
# Context: show
pending-show-you = Vy
# Context: upload_strip
pending-upload-strip-cancel-upload = Zrušit nahrávání
# Context: upload_strip
pending-upload-strip-the-message-may-already-have-reached-discord-check-the-conversation = Zpráva již možná dorazila do Discordu. Před dalším odesláním konverzaci zkontrolujte.

## crates/ui/src/polls.rs
# Context: card
polls-card-ended = Anketa skončila
# Context: card
polls-card-select-many = Vyberte jednu nebo více odpovědí
# Context: card
polls-card-select-one = Vyberte jednu odpověď
# Context: card
polls-card-final-results = Konečné výsledky
# Context: card
polls-card-awaiting-results = Čeká se na konečné výsledky
# Context: card
polls-card-hours-left = zbývá { $hours } h
# Context: card
polls-card-minutes-left = zbývá { $minutes } min
# Context: card
polls-card-in-progress = Probíhá
# Context: card
polls-card-vote-count-one = { $count } hlas
# Context: card
polls-card-vote-count-many = Hlasů: { $count }
# Context: card
polls-card-results-not-loaded = Výsledky nejsou načteny
# Context: card
polls-card-back-to-voting = Zpět k hlasování
# Context: card
polls-card-refresh-results = Obnovit výsledky
# Context: card
polls-card-show-results = Zobrazit výsledky
# Context: card
polls-card-remove-vote = Odebrat hlas
# Context: card
polls-card-vote = Hlasovat
# Context: card
polls-card-end-confirm = Ukončit tuto anketu pro všechny?
# Context: card
polls-card-end-now = Ukončit nyní
# Context: card
polls-card-end-poll = Ukončit anketu
# Context: voters
polls-voters-view = Zobrazit hlasující
# Context: voters
polls-voters-loading = Načítání hlasujících…
# Context: voters
polls-voters-none = Pro tuto odpověď nikdo nehlasoval.
# Context: creator
polls-creator-title = Vytvořit anketu
# Context: creator
polls-creator-question = Otázka
# Context: creator
polls-creator-question-hint = Na co se chcete zeptat?
# Context: creator
polls-creator-answers = Odpovědi
# Context: creator
polls-creator-answer-hint = Odpověď { $number }
# Context: creator
polls-creator-add-emoji = Přidat emoji
# Context: creator
polls-creator-change-emoji = Změnit emoji
# Context: creator
polls-creator-remove-answer = Odebrat odpověď
# Context: creator
polls-creator-add-answer = Přidat další odpověď
# Context: creator
polls-creator-duration = Doba trvání
# Context: creator
polls-creator-multiple-answers = Povolit více odpovědí
# Context: creator
polls-creator-post = Zveřejnit
# Context: creator
polls-creator-posting = Zveřejňování…
# Context: duration_label
polls-duration-1-hour = 1 hodina
# Context: duration_label
polls-duration-4-hours = 4 hodiny
# Context: duration_label
polls-duration-8-hours = 8 hodin
# Context: duration_label
polls-duration-24-hours = 24 hodin
# Context: duration_label
polls-duration-3-days = 3 dny
# Context: duration_label
polls-duration-1-week = 1 týden
# Context: duration_label
polls-duration-hours = Hodin: { $hours }

## crates/ui/src/post_menu.rs
# Context: context
# Context: context
post-menu-context-close-post = Zavřít příspěvek
# Context: context
post-menu-context-close-thread = Zavřít vlákno
# Context: context
post-menu-context-copy-link = Kopírovat odkaz
# Context: context
post-menu-context-copy-thread-id = Kopírovat ID vlákna
# Context: context
post-menu-context-delete-post = Smazat příspěvek
# Context: context
post-menu-context-delete-thread = Smazat vlákno
# Context: context
post-menu-context-edit-post = Upravit příspěvek
# Context: context
post-menu-context-edit-tags = Upravit značky
# Context: context
post-menu-context-edit-thread = Upravit vlákno
# Context: context
# Context: context
post-menu-context-follow-post = Sledovat příspěvek
# Context: context
post-menu-context-follow-this-post-to-change-its-notifications = Chcete-li změnit oznámení, začněte tento příspěvek sledovat.
# Context: context
post-menu-context-follow-this-thread-to-change-its-notifications = Chcete-li změnit oznámení, začněte toto vlákno sledovat.
# Context: context
post-menu-context-follow-thread = Sledovat vlákno
# Context: context
post-menu-context-loading = Načítání
# Context: context
post-menu-context-lock-post = Zamknout příspěvek
# Context: context
post-menu-context-lock-thread = Zamknout vlákno
# Context: context
post-menu-context-mark-as-read = Označit jako přečtené
# Context: context
post-menu-context-mute-post = Ztlumit příspěvek
# Context: context
post-menu-context-mute-thread = Ztlumit vlákno
# Context: context
post-menu-context-notification-settings = Nastavení oznámení
# Context: context
post-menu-context-open-post = Otevřít příspěvek
# Context: context
post-menu-context-open-thread = Otevřít vlákno
# Context: context
post-menu-context-pin-post = Připnout příspěvek
# Context: context
post-menu-context-pin-thread = Připnout vlákno
# Context: context
# Context: context
post-menu-context-retry = Zkuste to znovu
# Context: context
post-menu-context-settings = nastavení
# Context: context
post-menu-context-unfollow-post = Přestat sledovat příspěvek
# Context: context
post-menu-context-unfollow-thread = Přestat sledovat vlákno
# Context: context
post-menu-context-unlock-post = Odemknout příspěvek
# Context: context
post-menu-context-unlock-thread = Odemknout vlákno
# Context: context
post-menu-context-unmute-post = Zrušit ztlumení příspěvku
# Context: context
post-menu-context-unmute-thread = Zrušit ztlumení vlákna
# Context: context
post-menu-context-unpin-post = Odepnout příspěvek
# Context: context
post-menu-context-unpin-thread = Odepnout vlákno
# Context: noun_action
post-menu-noun-action-post = Zveřejnit
# Context: noun
post-menu-noun-post = Zveřejnit
# Context: noun
post-menu-noun-thread = Vlákno
# Context: show
post-menu-show-cancel = Zrušit
# Context: show
post-menu-show-delete = Vymazat
# Context: show
post-menu-show-dismiss = Zavřít
# Context: show
post-menu-show-edit = Upravit
# Context: show
post-menu-show-its-messages-will-be-permanently-deleted-this-cannot-be-undone = Jeho zprávy budou trvale smazány. Toto nelze vrátit zpět.
# Context: show
post-menu-show-save-changes = Uložit změny
# Context: show
post-menu-show-the-action-could-not-be-started = Akci nelze spustit.
# Context: show
post-menu-show-title = titul
# Context: show
post-menu-show-you-no-longer-have-permission-to-change-this-conversation = Již nemáte oprávnění tuto konverzaci měnit.

## crates/ui/src/profile_edit.rs
# Context: form
profile-edit-form-change = Přeměna
# Context: form
profile-edit-form-choose-profile-color = Vyberte barvu profilu
# Context: form
profile-edit-form-custom-color = Vlastní barva
# Context: form
profile-edit-form-leave-blank-to-use-your-username = Chcete-li použít své uživatelské jméno, ponechte prázdné.
# Context: form
profile-edit-form-new-picture-chosen-save-to-upload-it = Vybrán nový obrázek. Uložit a nahrát jej.
# Context: form
profile-edit-form-png-jpeg-gif-or-webp-up-to-8-mb-cropped = PNG, JPEG, GIF nebo WebP až 8 MB. Oříznuté na čtverec.
# Context: form
profile-edit-form-profile-color = Barva profilu
# Context: form
profile-edit-form-profile-picture = Profilový obrázek
# Context: form
profile-edit-form-remove = Odstranit
# Context: form
profile-edit-form-tints-your-banner-when-you-have-not-set-a-banner = Tónuje váš banner, když jste nenastavili obrázek banneru.
# Context: form
profile-edit-form-undo = Vrátit zpět
# Context: form
profile-edit-form-use-default = Použít výchozí
# Context: form
profile-edit-form-your-picture-will-be-removed-when-you-save = Váš obrázek bude při uložení odstraněn.
# Context: preview
profile-edit-preview-about-me = O mně
# Context: preview
profile-edit-preview-change-profile-picture = Změnit profilový obrázek
# Context: preview
profile-edit-preview-preview = Náhled
# Context: show
profile-edit-show-cancel = Zrušit
# Context: show
profile-edit-show-check-character-limits-and-remove-control-characters-a-display-name = Zkontrolujte limity znaků a odstraňte kontrolní znaky. Zobrazovaný název nemůže obsahovat pouze mezery.
# Context: show
profile-edit-show-loading-your-profile = Načítání vašeho profilu…
# Context: show
profile-edit-show-profile-saved = Profil uložen
# Context: show
profile-edit-show-reconnect-to-save-your-profile = Pro uložení profilu se znovu připojte.
# Context: show
profile-edit-show-reload-profile = Znovu načíst profil
# Context: show
profile-edit-show-save-changes = Uložte změny
# Context: show
profile-edit-show-saved-in-preview = Uloženo v náhledu
# Context: show
profile-edit-show-saving-profile = Ukládání profilu…
# Context: show
profile-edit-show-you-have-unsaved-changes = Máte neuložené změny.
profile-edit-scope-main = Hlavní profil
profile-edit-scope-server = Profily pro servery
profile-edit-server-choose-server = Vyberte server
profile-edit-server-no-servers = Zatím žádné servery
profile-edit-server-no-servers-detail = Připojte se k serveru a nastavte si pro něj vlastní profil.
profile-edit-server-nickname = Přezdívka na serveru
profile-edit-server-nickname-hint = Ponechte prázdné, chcete-li použít své zobrazované jméno.
profile-edit-server-nickname-no-permission = Na tomto serveru nemáte oprávnění změnit si přezdívku.
profile-edit-server-picture = Avatar na serveru
profile-edit-server-picture-remove-hint = Po uložení se místo avataru na serveru použije váš hlavní obrázek.
profile-edit-server-pronouns-hint = Ponechte prázdné, chcete-li použít zájmena z hlavního profilu.
profile-edit-server-about-me-hint = Ponechte prázdné, chcete-li použít O mně z hlavního profilu.
profile-edit-server-nitro-hint = Avatary, zájmena a O mně pro servery mohou na Discordu vyžadovat Nitro.
profile-edit-server-loading = Načítání vašeho profilu na serveru…
profile-edit-server-reload = Znovu načíst profil na serveru
profile-edit-server-saving = Ukládání profilu na serveru…
profile-edit-server-saved = Profil na serveru uložen
profile-edit-server-reconnect = Pro uložení profilu na serveru se znovu připojte.
profile-edit-server-invalid = Zkontrolujte limity znaků a odstraňte řídicí znaky. Přezdívka nemůže obsahovat pouze mezery.
profile-edit-server-discard-title = Zahodit neuložené změny profilu na serveru?
profile-edit-server-discard-detail = Přepnutím serveru zahodíte neuložené úpravy na aktuálním serveru.
profile-edit-server-discard-confirm = Zahodit a přepnout
profile-edit-server-discard-cancel = Pokračovat v úpravách

## crates/ui/src/profiles.rs
# Context: activity_card
profiles-activity-card-activity-options = Možnosti aktivity
# Context: activity_card
profiles-activity-card-copy-activity = Kopírovat aktivitu
# Context: activity_row
profiles-activity-row-show = Zobrazit
# Context: activity_verb
profiles-activity-verb-activity = Aktivita
# Context: activity_verb
profiles-activity-verb-competing-in = Soutěží v
# Context: activity_verb
profiles-activity-verb-listening-to = Poslouchá
# Context: activity_verb
profiles-activity-verb-playing = Hraje
# Context: activity_verb
profiles-activity-verb-streaming = Streamuje
# Context: activity_verb
profiles-activity-verb-watching = Sleduje
# Context: more_menu
# Context: more_menu
# Context: more_menu
profiles-view-full-profile = Zobrazit celý profil
profiles-copy-username = Kopírovat uživatelské jméno
profiles-ignore = Ignorovat
profiles-unignore = Přestat ignorovat
profiles-report-user-profile = Nahlásit profil uživatele
profiles-show-activity = AKTIVITA
profiles-show-connections = PROPOJENÍ
profiles-show-friends-since = PŘÁTELÉ OD
profiles-show-note = POZNÁMKA
profiles-show-note-hint = Kliknutím přidáte poznámku
profiles-show-note-only-you = Vidíte jen vy
# Context: more_menu
profiles-more-menu-copy-webhook-id = Zkopírujte ID webhooku
# Context: more_menu
profiles-more-menu-edit-main-profile = Upravit hlavní profil
# Context: more_menu
profiles-more-menu-mute = Ztlumit
# Context: more_menu
# Context: more_menu
# Context: more_menu
# Context: more_menu
profiles-more-menu-remove-friend = Odebrat přítele
# Context: more_menu
# Context: more_menu
profiles-more-menu-unmute = Zrušit ztlumení
# Context: role_chips
profiles-role-chips-show-remaining-roles = Zobrazit zbývající role
profiles-role-chips-add-role = Přidat roli
# Context: server_tag
profiles-server-tag-server = server
# Context: server_tag
profiles-server-tag-server-tag = Značka serveru
# Context: show
profiles-show-about-me = O MNĚ
# Context: show
profiles-show-copy-webhook-id = Zkopírujte ID webhooku
# Context: show
profiles-show-edit-profile = Upravit profil
profiles-show-edit-server-profile = Upravit profil na serveru
# Context: show
profiles-show-loading-profile = Načítání profilu…
# Context: show
profiles-show-member-since = ČLENEM OD
# Context: show
profiles-show-message = Zpráva
# Context: show
profiles-show-more = Více
# Context: show
profiles-show-mutual-friend = Vzájemný přítel
# Context: show
profiles-show-mutual-friends = Vzájemní přátelé
# Context: show
profiles-show-mutual-server = Vzájemný server
# Context: show
profiles-show-mutual-servers = Vzájemné servery
# Context: show
profiles-show-offline-preview-synthetic = Offline náhled · syntetický
# Context: show
profiles-show-retry-profile = Opakovat profil
# Context: show
profiles-show-roles = ROLE
# Context: show
profiles-show-server = server
# Context: show
profiles-show-server-2 = Server
# Context: show
profiles-show-server-tag = Značka serveru
# Context: show
profiles-show-unable-to-load-parts-of-profile = Části profilu nelze načíst
# Context: show
profiles-show-view-banner = Zobrazit banner
# Context: show
profiles-show-view-profile-picture = Zobrazit profilový obrázek

## crates/ui/src/reactions.rs
# Context: add_button
reactions-add-button-add-reaction = Přidejte reakci
# Context: quick_button
reactions-quick-react = Reagovat { $emoji }
# Context: show
reactions-show-reactions-unavailable = Reakce nedostupné
# Context: show
reactions-show-reload-reactions = Znovu načíst reakce
# Context: show_users
reactions-show-users-close = Zavřít
# Context: show_users
reactions-show-users-load-more = Načíst více
# Context: show_users
reactions-show-users-loading-reactions = Načítání reakcí…
# Context: show_users
reactions-show-users-nobody-currently-has-this-reaction = Tuto reakci v současné době nikdo nemá.
# Context: show_users
reactions-show-users-reactions = Reakce
# Context: show_users
reactions-show-users-retry = Zkuste to znovu
# Context: show_users
reactions-show-users-too-long = Tento seznam je příliš dlouhý, takže nelze zobrazit všechny.

## crates/ui/src/reading.rs
# Context: chat_reading_settings
reading-chat-reading-settings-animate-gifs = Animujte GIFy
# Context: chat_reading_settings
reading-chat-reading-settings-animate-wheel-movement-and-jumps-between-messages = Animujte pohyb kolečka a přeskakování mezi zprávami.
# Context: chat_reading_settings
reading-chat-reading-settings-ask-before-opening-external-links-discord-links-always-open-directly = Před otevřením externích odkazů se zeptejte. Discord odkazy se vždy otevírají přímo.
# Context: chat_reading_settings
reading-chat-reading-settings-confirm-before-opening-links = Před otevřením odkazů potvrďte
# Context: chat_reading_settings
reading-chat-reading-settings-hide-image-and-gif-links = Skrýt odkazy na obrázky a GIF
# Context: chat_reading_settings
reading-chat-reading-settings-hide-standalone-links-when-their-image-or-gif-preview-is = Skrýt samostatné odkazy, když se zobrazí jejich obrázek nebo náhled GIF.
reading-chat-reading-settings-blur-spoiler-media = Rozmazat média se spoilerem
reading-chat-reading-settings-blur-spoiler-media-description = Zobrazit obrázky a videa označená jako spoiler jako rozmazané náhledy místo tlačítka pro odkrytí.
reading-chat-reading-settings-hide-blocked-messages = Skrýt zprávy blokovaných uživatelů
reading-chat-reading-settings-hide-blocked-messages-description = Zprávy blokovaných uživatelů se ve výchozím stavu sbalí do řádku „Blokované zprávy“. Po zapnutí se tyto řádky na tomto zařízení úplně odstraní. Zprávy na Discordu zůstanou a stav přečtení se nezmění.
reading-chat-reading-settings-hide-ignored-messages = Skrýt také zprávy ignorovaných uživatelů
reading-chat-reading-settings-hide-ignored-messages-description = Úplně odstraní i zprávy ignorovaných uživatelů, místo aby se sbalily do řádku „Ignorované zprávy“. Při neznámém stavu vztahu se zpráva nikdy neskryje ani nesbalí.
# Context: chat_reading_settings
reading-chat-reading-settings-links = Odkazy
# Context: chat_reading_settings
reading-chat-reading-settings-messages-and-media = Zprávy a média
# Context: chat_reading_settings
reading-chat-reading-settings-mouse-wheel-and-trackpad-movement-100-is-the-default = Pohyb kolečka myši a trackpadu. Výchozí hodnota je 100 %.
# Context: chat_reading_settings
reading-chat-reading-settings-reset-chat = Resetovat chat
# Context: chat_reading_settings
reading-chat-reading-settings-scrolling = Posouvání
# Context: chat_reading_settings
reading-chat-reading-settings-scrolling-speed = Rychlost rolování
reading-chat-reading-settings-show-server-tags = Zobrazovat značky serverů v chatu
reading-chat-reading-settings-show-server-tags-description = Zobrazí značku serveru, kterou má člověk u svého jména ve zprávách.
reading-chat-reading-settings-show-server-tags-hidden-everywhere = Vypnuto, protože je vypnuto Vzhled › Značky serverů.
# Context: chat_reading_settings
reading-chat-reading-settings-smooth-scrolling = Plynulé rolování
# Context: chat_reading_settings
reading-chat-reading-settings-middle-click-scrolling = Posouvání prostředním tlačítkem
# Context: chat_reading_settings
reading-chat-reading-settings-middle-click-scrolling-description = Stiskněte kolečko myši a pohybem ukazatele posouvejte. Když je vypnuto, prostřední tlačítko v Linuxu vloží vybraný text, pokud ho nepoužívá žádná zkratka.
# Context: chat_reading_settings
reading-chat-reading-settings-compact-message-spacing = Kompaktní zprávy
# Context: chat_reading_settings
reading-chat-reading-settings-tighter-gaps-between-message-groups = Jména vedle zpráv, s menšími mezerami mezi zprávami a oddělovači.
# Context: chat_reading_settings
reading-chat-reading-settings-show-avatars-in-compact-mode = Zobrazovat avatary v kompaktním režimu
# Context: chat_reading_settings
reading-chat-reading-settings-show-avatars-in-compact-mode-description = Malé avatary autorů vedle uživatelských jmen, když je zapnutý kompaktní režim.
# Context: chat_reading_settings
reading-chat-reading-settings-visible-chat-gifs-play-automatically = Viditelné GIFy chatu se přehrávají automaticky. Když je to vypnuté, GIF se přehraje, když na něj najedete myší nebo ho otevřete.
# Context: layout_settings
reading-layout-settings-channel-and-conversation-list-width-in-wide-windows = Šířka seznamu kanálů a konverzací v širokých oknech.
# Context: layout_settings
reading-layout-settings-keep-the-server-member-list-open = Seznam členů serveru zůstane otevřený, když je okno dostatečně široké.
# Context: layout_settings
reading-layout-settings-keep-the-member-list-open-in-direct-messages = Seznam členů zůstane otevřený v přímých a skupinových zprávách, když je okno dostatečně široké.
# Context: layout_settings
reading-layout-settings-layout = Rozložení
# Context: layout_settings
reading-layout-settings-reset-layout = Obnovit rozložení
# Context: layout_settings
reading-layout-settings-server-icons-left-of-the-channel-list = Sloupec ikon serverů vlevo od seznamu kanálů. Přepnout ho jde i zkratkou Přepnout seznam serverů.
# Context: layout_settings
reading-layout-settings-show-server-list = Zobrazit seznam serverů
# Context: layout_settings
reading-layout-settings-show-people-in-servers = Zobrazit lidi na serverech
# Context: layout_settings
reading-layout-settings-show-people-in-direct-messages = Zobrazit lidi v přímých zprávách
# Context: layout_settings
reading-layout-settings-sidebar-width = Šířka boční lišty
# Context: reading_save_notice
reading-reading-save-notice-retry-saving-reading-settings = Zkuste znovu uložit nastavení čtení
# Context: zoom_row
reading-zoom-row-scales-text-and-controls-across-the-app = Mění měřítko textu a ovládacích prvků v celé aplikaci.
# Context: zoom_row
reading-zoom-row-zoom = Přiblížení

## crates/ui/src/screen.rs
# Context: body
screen-body-frame-rate = Snímková frekvence
# Context: body
screen-body-include-the-pointer-in-the-shared-video = Zahrnout ukazatel do sdíleného videa.
# Context: body
screen-body-quality = Kvalitní
# Context: body
screen-body-source = Zdroj
# Context: body
screen-preview-paused-title = Váš stream stále běží!
# Context: body
screen-preview-paused-body = Náhled jsme pozastavili, abychom šetřili prostředky.
# Context: body
screen-body-quality-selection-does-not-require-nitro = Výběr kvality nevyžaduje Nitro.
# Context: body
screen-body-refresh = Obnovit
# Context: body
screen-body-screen-or-window = Obrazovka nebo okno
# Context: body
screen-body-send-what-your-mac-plays-along-with-the-screen-serein = Odesílejte, co váš Mac hraje, spolu s obrazovkou. Serein vlastní zvuk hovoru je vynechán.
# Context: body
screen-body-share-sound-from-other-apps-even-when-sharing-one-window = Sdílejte zvuk z jiných aplikací, i když sdílíte jedno okno. Serein vlastní zvuk je vynechán.
# Context: body
screen-body-share-system-audio = Sdílejte systémový zvuk
# Context: body
screen-body-share-the-shared-apps-sound-or-other-apps-for-a-screen = Sdílejte zvuk sdílené aplikace, nebo při sdílení obrazovky zvuk všech ostatních aplikací. Serein vlastní zvuk je vynechán.
# Context: body
screen-body-show-cursor = Zobrazit kurzor
# Context: body
screen-body-your-call-microphone-keeps-its-current-settings = Váš mikrofon hovoru si zachová aktuální nastavení.
# Context: show
screen-show-cancel = Zrušit
# Context: show
screen-show-choose-what-people-in-this-call-can-see = Vyberte, co mohou lidé v tomto hovoru vidět.
# Context: show
screen-show-share-screen = Sdílet obrazovku
screen-live-stream-settings = Nastavení streamu
screen-live-apply = Použít
# Context: show
screen-show-share-your-screen = Sdílejte svou obrazovku
# Context: show
screen-show-previous-screen-share-is-still-closing = Předchozí sdílení obrazovky se stále ukončuje.
# Context: source_list
screen-source-list-no-screens-or-windows-are-available-yet = Zatím nejsou k dispozici žádné obrazovky ani okna.

## crates/ui/src/search_filters.rs
# Context: choices
search-filters-choices-any = Žádný
# Context: show
search-filters-show-add-date = + Přidat datum
search-date-heading = Datum
search-date-help = Kdy byla zpráva odeslána
search-date-before = Před
search-date-after = Po
search-date-during = Během
search-date-remove = Odebrat datum
search-date-previous-month = Předchozí měsíc
search-date-next-month = Další měsíc
search-date-invalid = Vyberte datum po 1. lednu 2015.
search-date-invalid-range = Datum Po musí být dřívější než Před.
search-date-month-year =
    { $count ->
        [1] Leden { $year }
        [2] Únor { $year }
        [3] Březen { $year }
        [4] Duben { $year }
        [5] Květen { $year }
        [6] Červen { $year }
        [7] Červenec { $year }
        [8] Srpen { $year }
        [9] Září { $year }
        [10] Říjen { $year }
        [11] Listopad { $year }
        *[12] Prosinec { $year }
    }
search-date-weekday =
    { $count ->
        [0] Ne
        [1] Po
        [2] Út
        [3] St
        [4] Čt
        [5] Pá
        *[6] So
    }
# Context: show
search-filters-show-any = Žádný
# Context: show
search-filters-show-any-content = Jakýkoli obsah
# Context: show
search-filters-show-apply-filters = Použít filtry
# Context: show
search-filters-show-bot = bot
# Context: show
search-filters-show-bot-2 = Bot
# Context: show
search-filters-show-cancel = Zrušit
# Context: show
search-filters-show-choose-author-type = Vyberte typ autora
# Context: show
search-filters-show-clear-filters = Vymazat filtry
# Context: show
search-filters-show-embed = vložit
# Context: show
search-filters-show-embed-2 = Vložený obsah
# Context: show
search-filters-show-false = falešný
# Context: show
search-filters-show-false-2 = Ne
# Context: show
search-filters-show-file = soubor
# Context: show
search-filters-show-file-2 = Soubor
# Context: show
search-filters-show-filters = Filtry
# Context: show
search-filters-show-image = obraz
# Context: show
search-filters-show-image-2 = Obrázek
# Context: show
search-filters-show-link = odkaz
# Context: show
search-filters-show-link-2 = Odkaz
# Context: show
search-filters-show-narrow-this-search-down-to-the-messages-you-want = Zužte toto vyhledávání na požadované zprávy.
# Context: show
search-filters-show-remove-dates = Odebrat data
# Context: show
search-filters-show-sound = zvuk
# Context: show
search-filters-show-sound-2 = Zvuk
# Context: show
search-filters-show-true = věrný
# Context: show
search-filters-show-true-2 = Ano
# Context: show
search-filters-show-user = uživatel
# Context: show
search-filters-show-user-2 = Uživatel
# Context: show
search-filters-show-video = video
# Context: show
search-filters-show-video-2 = Video
# Context: show
search-filters-show-webhook = webhook
# Context: show
search-filters-show-webhook-2 = Webhook
# Context: show
search-filters-show-yyyy-mm-dd = YYYY-MM-DD
# Context: user_picker
search-filters-user-picker-choose-a-user = Vyberte uživatele
# Context: user_picker
search-filters-user-picker-no-matching-users = Žádní odpovídající uživatelé
# Context: user_picker
search-filters-user-picker-search-users = Hledat uživatele

## crates/ui/src/search.rs
# Context: header_input
search-header-input-close-search = Zavřít vyhledávání
# Context: header_input
search-header-input-search = Vyhledávání
# Context: open_filters
search-open-filters-dates-author-type-and-more = data, typ autora a další
# Context: open_filters
search-open-filters-from-a-specific-user = Od konkrétního uživatele
# Context: open_filters
search-open-filters-from-user = od: uživatel
# Context: open_filters
search-open-filters-has-link-embed-or-file = má: odkaz, vložení nebo soubor
# Context: open_filters
search-open-filters-includes-a-specific-type-of-data = Zahrnuje konkrétní typ dat
# Context: open_filters
search-open-filters-mentions-a-specific-user = Zmiňuje konkrétního uživatele
# Context: open_filters
search-open-filters-mentions-user = zmiňuje: uživatel
# Context: open_filters
search-open-filters-more-filters = Více filtrů
# Context: overlays
search-overlays-filters = Filtry
# Context: overlays
search-overlays-from = z
# Context: overlays
search-overlays-from-user = Od uživatele
# Context: overlays
search-overlays-mentions-user = Zmínky o uživateli
# Context: overlays
search-overlays-no-matching-users-in-this-conversation = V této konverzaci nejsou žádní odpovídající uživatelé.
# Context: overlays
search-overlays-search-for = Hledat
# Context: pane
search-pane-close = Zavřít
# Context: pane
search-pane-hide-matching-text-highlight = Skrýt zvýraznění shodného textu
# Context: pane
search-pane-indexing-is-incomplete-results-may-be-missing = Indexování je neúplné; výsledky mohou chybět.
# Context: pane
search-pane-messages-are-unavailable-while-disconnected-or-without-channel-access = Zprávy nejsou dostupné, pokud jste odpojeni nebo nemáte přístup ke kanálu.
# Context: pane
search-pane-newest-first = Nejdříve nejnovější
# Context: pane
search-pane-no-results = Žádné výsledky
# Context: pane
search-pane-nothing-on-this-page-matches-the-query = Nic na této stránce neodpovídá dotazu.
# Context: pane
search-pane-of = z
# Context: pane
search-pane-oldest-first = Nejdříve nejstarší
# Context: pane
search-pane-order-on-this-page = Objednávejte na této stránce
# Context: pane
search-pane-pinned-messages = Připnuté zprávy
# Context: pane
search-pane-reload-pins = Znovu načíst připnuté zprávy
# Context: pane
search-pane-search-this-conversation = Prohledejte tuto konverzaci
# Context: pane
search-pane-searching = Vyhledávání…
# Context: pane
search-pane-type-a-query-above-and-press-enter = Zadejte dotaz výše a stiskněte Enter.
# Context: pins_content
search-pins-content-loading-older-pins = Načítání starších pinů…
# Context: pins_content
search-pins-content-loading-pinned-messages = Načítání připnutých zpráv…
# Context: pins_content
search-pins-content-more-pins-may-exist-but-this-page-has-no-usable = Může existovat více pinů, ale tato stránka nemá použitelné pokračování.
# Context: pins_content
search-pins-content-older-pins = Starší připnuté zprávy
# Context: pins_content
search-pins-content-pinned-messages-are-unavailable-while-disconnected-or-without-channel-ac = Připnuté zprávy nejsou dostupné, pokud jste odpojeni nebo nemáte přístup ke kanálu.
# Context: pins_content
search-pins-content-retry-older-pins = Zkusit znovu načíst starší připnuté zprávy
# Context: pins_empty
search-pins-empty-this-channel-doesn-t-have-any-pinned-messages-yet =
    Tento kanál zatím nemá
        žádné připnuté zprávy.
# Context: pins_empty
search-pins-empty-this-direct-message-doesn-t-have-any-pinned-messages-yet =
    Tato přímá zpráva zatím nemá
        žádné připnuté zprávy.
# Context: pins_popout
search-pins-popout-close = Zavřít
# Context: pins_popout
search-pins-popout-pinned-messages = Připnuté zprávy
# Context: pins_popout
search-pins-popout-reload-pins = Znovu načíst připnuté zprávy
# Context: result_card
search-result-card-jump-to-message-from = Přejít na zprávu od
# Context: result_card
search-result-card-spoiler-media-open-the-message-to-reveal-it = Spoiler media – otevřete zprávu, abyste ji odhalili.

## crates/ui/src/select.rs
# Context: on_end_pass
select-on-end-pass-copy = Kopírovat

## crates/ui/src/server_admin.rs
# Context: date
server-admin-date-unknown = Neznámý
# Context: dialog
server-admin-dialog-30-days = 30 dní
# Context: dialog
server-admin-dialog-7-days = 7 dní
# Context: dialog
server-admin-dialog-cancel = Zrušit
# Context: dialog
server-admin-dialog-delete-emoji = Smazat Emoji
# Context: dialog
server-admin-dialog-emoji-name = Název emodži
# Context: dialog
server-admin-dialog-inactive-for = Neaktivní pro
# Context: dialog
# Context: dialog
server-admin-dialog-leave-blank-to-use-their-username = Chcete-li použít jejich uživatelské jméno, ponechte prázdné.
# Context: dialog
server-admin-dialog-nickname = Přezdívka
# Context: dialog
server-admin-dialog-preview = Náhled
# Context: dialog
server-admin-dialog-prune-members = Odebrat neaktivní členy
# Context: dialog
server-admin-dialog-save = Uložit
# Context: dialog
server-admin-dialog-use-their-username = Použijte jejich uživatelské jméno
# Context: emojis
server-admin-emojis-add-custom-emoji-that-anyone-can-use-in-this-server = Přidejte vlastní emotikony, které může na tomto serveru použít kdokoli. Animované emotikony GIF mohou používat členové s Discord Nitro.
# Context: emojis
server-admin-emojis-animated = Animovaný
# Context: emojis
server-admin-emojis-animated-emoji = Animované Emoji
# Context: emojis
server-admin-emojis-cancel = Zrušit
# Context: emojis
server-admin-emojis-delete-emoji = Smazat Emoji
# Context: emojis
server-admin-emojis-drag-and-drop-up-to-10-images-onto-this-page = Přetáhněte na tuto stránku až 10 obrázků nebo vyberte soubory. Před nahráním zkontrolujte jejich jména.
# Context: emojis
server-admin-emojis-emoji = Emoji
# Context: emojis
server-admin-emojis-emoji-2 = emotikony
# Context: emojis
server-admin-emojis-emoji-actions = Akce emodži
# Context: emojis
server-admin-emojis-emoji-name-232-letters-numbers-or-underscores = Název emodži: 2–32 písmen, číslic nebo podtržítek
# Context: emojis
server-admin-emojis-emoji-names-must-use-232-letters-numbers-or-underscores = Názvy emodži musí obsahovat 2–32 písmen, číslic nebo podtržítek.
# Context: emojis
server-admin-emojis-image = Obrázek
# Context: emojis
server-admin-emojis-name = Jméno
# Context: emojis
server-admin-emojis-preparing-emoji-images = Příprava obrázků emodži...
# Context: emojis
server-admin-emojis-remove = Odstranit
# Context: emojis
server-admin-emojis-rename = Přejmenovat
# Context: emojis
server-admin-emojis-review-uploads = Zkontrolujte nahraná videa
# Context: emojis
server-admin-emojis-slots-available = sloty k dispozici
# Context: emojis
server-admin-emojis-static = Statický
# Context: emojis
server-admin-emojis-unknown = Neznámý
# Context: emojis
server-admin-emojis-upload = Nahrát
# Context: emojis
server-admin-emojis-upload-emoji = Nahrajte emotikony
# Context: emojis
server-admin-emojis-uploaded-by = Nahrál(a).
# Context: join_method
server-admin-join-method-application = Aplikace
# Context: join_method
server-admin-join-method-bot = Bot
# Context: join_method
server-admin-join-method-discovery = Objev
# Context: join_method
server-admin-join-method-integration = Integrace
# Context: join_method
server-admin-join-method-invite = Pozvat
# Context: join_method
server-admin-join-method-linked-lobby = Propojená lobby
# Context: join_method
server-admin-join-method-student-hub = Studentské centrum
# Context: join_method
server-admin-join-method-unknown = Neznámý
# Context: join_method
server-admin-join-method-vanity-url = Vanity URL
# Context: member_card
# Context: member_card
server-admin-member-card-join-method = Metoda spojení
# Context: member_card
server-admin-member-card-joined-discord = Připojil se k Discordu
# Context: member_card
# Context: member_card
# Context: member_card
server-admin-member-card-member-since = Členem od
# Context: member_menu
# Context: member_menu
server-admin-member-menu-change-nickname = Změňte přezdívku
# Context: member_menu
server-admin-member-menu-copy-user-id = Kopírovat ID uživatele
# Context: member_menu
server-admin-member-menu-kick = Vyhodit
# Context: member_menu
server-admin-member-menu-message = Zpráva
# Context: member_menu
server-admin-member-menu-profile = Profil
# Context: member_menu
# Context: member_menu
# Context: members
# Context: members
# Context: members
server-admin-members-member-actions = Akce členů
# Context: members
server-admin-members-newest-discord-accounts = Nejnovější Discord účty
# Context: members
server-admin-members-newest-members = Nejnovější členové
# Context: members
# Context: members
server-admin-members-no-members-match-this-search = Tomuto vyhledávání neodpovídají žádní členové.
# Context: members
# Context: members
server-admin-members-oldest-discord-accounts = Nejstarší účty Discord
# Context: members
server-admin-members-oldest-members = Nejdéle přítomní členové
# Context: members
server-admin-members-prune = Odebrat neaktivní členy
# Context: members
server-admin-members-recent-members = Nedávní členové
# Context: members
server-admin-members-search-by-username-or-id = Vyhledávejte podle uživatelského jména nebo ID
# Context: members
server-admin-members-server-members = Členové serveru
# Context: members
server-admin-members-show-the-members-page-in-the-channel-list-to-quickly = Zobrazte stránku členů v seznamu kanálů, abyste rychle viděli poslední připojení a členy označené kvůli neobvyklé aktivitě.
# Context: members
server-admin-members-showing = Zobrazení
# Context: show
server-admin-show-loading = Načítání...
# Context: show
server-admin-show-reload = Znovu načíst
# Context: show
server-admin-show-saving-changes = Ukládání změn...
# Context: signals
server-admin-signals-rejoined = Znovu se připojil
# Context: signals
server-admin-signals-server-tag-flagged = Značka serveru byla označena
# Context: signals
server-admin-signals-timed-out = Vypršel časový limit
# Context: signals
server-admin-signals-unusual-dm-activity = Neobvyklá aktivita DM
# Context: signals
server-admin-signals-username-flagged = Uživatelské jméno bylo označeno

## crates/ui/src/server_audit_log.rs
# Context: action_text
server-audit-log-action-text-accepted-creator-monetization-terms = Přijaté podmínky zpeněžení autorů
# Context: action_text
server-audit-log-action-text-added-bot = Přidán bot
# Context: action_text
server-audit-log-action-text-banned-member = Zakázaný člen
# Context: action_text
server-audit-log-action-text-blocked-message-with-automod = Blokovaná zpráva pomocí AutoMod
# Context: action_text
server-audit-log-action-text-created-automod-rule = Vytvořeno pravidlo AutoMod
# Context: action_text
server-audit-log-action-text-created-channel = Vytvořený kanál
# Context: action_text
server-audit-log-action-text-created-channel-permission-overwrite = Přepsání oprávnění kanálu bylo vytvořeno
# Context: action_text
server-audit-log-action-text-created-creator-monetization-request = Vytvořena žádost o zpeněžení autora
# Context: action_text
server-audit-log-action-text-created-emoji = Vytvořeno emotikony
# Context: action_text
server-audit-log-action-text-created-home-settings = Vytvořeno domácí nastavení
# Context: action_text
server-audit-log-action-text-created-integration = Vytvořená integrace
# Context: action_text
server-audit-log-action-text-created-invite = Pozvánka vytvořena
# Context: action_text
server-audit-log-action-text-created-onboarding = Vytvořeno onboarding
# Context: action_text
server-audit-log-action-text-created-onboarding-prompt = Byla vytvořena výzva k registraci
# Context: action_text
server-audit-log-action-text-created-role = Vytvořená role
# Context: action_text
server-audit-log-action-text-created-scheduled-event = Vytvořená naplánovaná událost
# Context: action_text
server-audit-log-action-text-created-soundboard-sound = Vytvořil zvuk soundboard
# Context: action_text
server-audit-log-action-text-created-stage = Vytvořil pódium
# Context: action_text
server-audit-log-action-text-created-sticker = Vytvořená nálepka
# Context: action_text
server-audit-log-action-text-created-thread = Vytvořeno vlákno
# Context: action_text
server-audit-log-action-text-created-voice-channel-status = Vytvořen stav hlasového kanálu
# Context: action_text
server-audit-log-action-text-created-webhook = Vytvořen webhook
# Context: action_text
server-audit-log-action-text-deleted-automod-rule = Smazané pravidlo AutoMod
# Context: action_text
server-audit-log-action-text-deleted-channel = Kanál byl smazán
# Context: action_text
server-audit-log-action-text-deleted-channel-permission-overwrite = Přepsání oprávnění kanálu bylo smazáno
# Context: action_text
server-audit-log-action-text-deleted-emoji = Smazané emotikony
# Context: action_text
server-audit-log-action-text-deleted-integration = Smazaná integrace
# Context: action_text
server-audit-log-action-text-deleted-invite = Pozvánka byla smazána
# Context: action_text
server-audit-log-action-text-deleted-message = Smazaná zpráva
# Context: action_text
server-audit-log-action-text-deleted-messages = Smazané zprávy
# Context: action_text
server-audit-log-action-text-deleted-onboarding-prompt = Výzva k registraci byla smazána
# Context: action_text
server-audit-log-action-text-deleted-role = Smazaná role
# Context: action_text
server-audit-log-action-text-deleted-scheduled-event = Naplánovaná událost byla smazána
# Context: action_text
server-audit-log-action-text-deleted-soundboard-sound = Smazal zvuk soundboardu
# Context: action_text
server-audit-log-action-text-deleted-stage = Smazal pódium
# Context: action_text
server-audit-log-action-text-deleted-sticker = Smazaná nálepka
# Context: action_text
server-audit-log-action-text-deleted-thread = Smazané vlákno
# Context: action_text
server-audit-log-action-text-deleted-voice-channel-status = Stav hlasového kanálu byl smazán
# Context: action_text
server-audit-log-action-text-deleted-webhook = Webhook byl smazán
# Context: action_text
server-audit-log-action-text-disconnected-member = Odpojený člen
# Context: action_text
server-audit-log-action-text-flagged-message-with-automod = Zpráva označená pomocí AutoMod
# Context: action_text
server-audit-log-action-text-kicked-member = Vykopl člena
# Context: action_text
server-audit-log-action-text-moved-member = Přesunutý člen
# Context: action_text
server-audit-log-action-text-pinned-message = Připnul zprávu
# Context: action_text
server-audit-log-action-text-pruned-members = Odebral neaktivní členy
# Context: action_text
server-audit-log-action-text-quarantined-member-with-automod = AutoMod umístil člena do karantény
# Context: action_text
server-audit-log-action-text-timed-out-member-with-automod = AutoMod dočasně omezil člena
# Context: action_text
server-audit-log-action-text-unbanned-member = Zrušil zákaz člena
# Context: action_text
server-audit-log-action-text-unpinned-message = Odepnul zprávu
# Context: action_text
server-audit-log-action-text-updated-application-command-permissions = Aktualizoval oprávnění příkazů aplikace
# Context: action_text
server-audit-log-action-text-updated-automod-rule = Aktualizoval pravidlo AutoMod
# Context: action_text
server-audit-log-action-text-updated-channel = Aktualizoval kanál
# Context: action_text
server-audit-log-action-text-updated-channel-permission-overwrite = Aktualizoval přepsání oprávnění kanálu
# Context: action_text
server-audit-log-action-text-updated-emoji = Aktualizoval emoji
# Context: action_text
server-audit-log-action-text-updated-home-settings = Aktualizoval nastavení domovské stránky
# Context: action_text
server-audit-log-action-text-updated-integration = Aktualizoval integraci
# Context: action_text
server-audit-log-action-text-updated-invite = Aktualizoval pozvánku
# Context: action_text
server-audit-log-action-text-updated-member = Aktualizoval člena
# Context: action_text
server-audit-log-action-text-updated-member-roles = Aktualizoval role člena
# Context: action_text
server-audit-log-action-text-updated-onboarding = Aktualizoval úvodní nastavení
# Context: action_text
server-audit-log-action-text-updated-onboarding-prompt = Aktualizoval výzvu úvodního nastavení
# Context: action_text
server-audit-log-action-text-updated-role = Aktualizoval roli
# Context: action_text
server-audit-log-action-text-updated-scheduled-event = Aktualizoval naplánovanou událost
# Context: action_text
server-audit-log-action-text-updated-server-settings = Aktualizoval nastavení serveru
# Context: action_text
server-audit-log-action-text-updated-soundboard-sound = Aktualizoval zvuk soundboardu
# Context: action_text
server-audit-log-action-text-updated-stage = Aktualizoval pódium
# Context: action_text
server-audit-log-action-text-updated-sticker = Aktualizoval samolepku
# Context: action_text
server-audit-log-action-text-updated-thread = Aktualizoval vlákno
# Context: action_text
server-audit-log-action-text-updated-webhook = Aktualizoval webhook
# Context: details
server-audit-log-details-no-additional-details-were-provided-for-this-event = K této události nebyly poskytnuty žádné další podrobnosti.
# Context: event_icon
server-audit-log-event-icon-unknown-action = Neznámá akce
# Context: show
server-audit-log-show-all-actions = Všechny akce
# Context: show
server-audit-log-show-all-users = Všichni uživatelé
# Context: show
server-audit-log-show-audit-log = Protokol auditu
# Context: show
server-audit-log-show-filter-by-action = Filtrovat podle akce
# Context: show
server-audit-log-show-filter-by-user = Filtrovat podle uživatele
# Context: show
server-audit-log-show-load-more = Načíst více
# Context: show
server-audit-log-show-loading-audit-log = Načítání protokolu auditu…
# Context: show
server-audit-log-show-no-audit-log-entries-match-these-filters = Těmto filtrům neodpovídají žádné záznamy protokolu auditu.
# Context: show
server-audit-log-show-reload = Znovu načíst
# Context: show
server-audit-log-show-the-audit-log-reached-its-local-entry-or-memory-limit = Protokol auditu dosáhl limitu místního záznamu nebo paměti. Upravte filtry, abyste našli další události.
# Context: summary
server-audit-log-summary-performed-action = provedl akci
# Context: summary
server-audit-log-summary-unknown-user = Neznámý uživatel

## crates/ui/src/server_integrations.rs
# Context: app
server-integrations-app-added-by = Přidáno uživatelem
# Context: app
server-integrations-app-disabled = Zakázáno
# Context: app
server-integrations-app-enabled = Povoleno
# Context: app
server-integrations-app-remove-integration = Odebrat integraci
# Context: app
server-integrations-app-service = Servis
# Context: app
server-integrations-app-this-integration-is-no-longer-available = Tato integrace již není k dispozici.
# Context: copy_button
server-integrations-copy-button-copied = Zkopírováno!
# Context: copy_button
server-integrations-copy-button-copy-webhook-url = Zkopírujte adresu URL webhooku
# Context: editor
server-integrations-editor-cancel = Zrušit
# Context: editor
server-integrations-editor-channel = Kanál
# Context: editor
server-integrations-editor-choose-a-channel = Vyberte kanál
# Context: editor
server-integrations-editor-name = Jméno
# Context: editor
server-integrations-editor-reset = Resetovat
# Context: editor
server-integrations-editor-use-180-characters-without-control-characters-or-the-reserved-names = Použijte 1–80 znaků bez řídicích znaků nebo vyhrazených názvů Discord a Clyde.
# Context: overview
server-integrations-overview-added-by = Přidáno uživatelem
# Context: overview
server-integrations-overview-bots-and-apps = Roboti a aplikace
# Context: overview
server-integrations-overview-customize-your-server-with-integrations-manage-webhooks-followed-channel = Přizpůsobte si server pomocí integrací. Spravujte webhooky, sledované kanály a aplikace připojené k vašemu serveru.
# Context: overview
server-integrations-overview-learn-more-about-managing-integrations = Další informace o správě integrací.
# Context: overview
server-integrations-overview-manage = Spravovat >
# Context: overview
server-integrations-overview-manage-webhooks-and-followed-channels-posting-to-this-channel = Spravujte webhooky a sledované kanály přispívající na tento kanál.
# Context: overview
server-integrations-overview-no-integrations-in-this-server = Na tomto serveru nejsou žádné integrace.
# Context: overview
server-integrations-overview-showing-the-first-50-integrations-returned-by-discord = Zobrazuje prvních 50 integrací vrácených Discordem.
# Context: show
server-integrations-show-channels-followed = Sledované kanály
# Context: show
server-integrations-show-create-webhook = Vytvořte webhook
# Context: show
server-integrations-show-edit-webhook = Upravit webhook
# Context: show
server-integrations-show-integrations = < Integrace
# Context: show
server-integrations-show-integrations-2 = Integrace
# Context: show
server-integrations-show-loading-integrations = Načítání integrací...
# Context: show
server-integrations-show-manage-integration = Spravovat integraci
# Context: show
server-integrations-show-reload = Znovu načíst
# Context: show
server-integrations-show-reload-integrations = Znovu načíst integrace
# Context: show
server-integrations-show-reload-integrations-before-making-more-changes-your-draft-will-be = Před provedením dalších změn znovu načtěte integrace. Váš koncept bude zachován.
# Context: show
server-integrations-show-updating-integrations = Aktualizace integrací...
# Context: show
server-integrations-show-webhooks = Webhooky
# Context: summary_card
server-integrations-summary-card-app = App
# Context: summary_card
server-integrations-summary-card-bot = Bot
# Context: summary_card
server-integrations-summary-card-twitch = Škubnutí
# Context: summary_card
server-integrations-summary-card-youtube = YouTube
# Context: webhooks
server-integrations-webhooks-delete = Vymazat
# Context: webhooks
server-integrations-webhooks-edit = Upravit
# Context: webhooks
server-integrations-webhooks-learn-more-about-following-channels = Další informace o sledování kanálů
# Context: webhooks
server-integrations-webhooks-no-channels-followed = Nebyly sledovány žádné kanály.
# Context: webhooks
server-integrations-webhooks-no-webhooks-yet = Zatím žádné webhooky.
# Context: webhooks
server-integrations-webhooks-posting-to = Odesílání do
# Context: webhooks
server-integrations-webhooks-posts-from-these-followed-channels-are-delivered-to-your-server = Příspěvky z těchto sledovaných kanálů jsou doručovány na váš server.
# Context: webhooks
server-integrations-webhooks-send-updates-from-your-apps-and-services-to-a-channel = Odesílejte aktualizace ze svých aplikací a služeb do kanálu na tomto serveru.
# Context: webhooks
server-integrations-webhooks-unfollow = Přestat sledovat

## crates/ui/src/server_invite.rs
# Context: expiry_label
server-invite-expiry-label-1-day = 1 den
# Context: expiry_label
server-invite-expiry-label-1-hour = 1 hodina
# Context: expiry_label
server-invite-expiry-label-12-hours = 12 hodin
# Context: expiry_label
server-invite-expiry-label-30-days = 30 dní
# Context: expiry_label
server-invite-expiry-label-30-minutes = 30 minut
# Context: expiry_label
server-invite-expiry-label-6-hours = 6 hodin
# Context: expiry_label
server-invite-expiry-label-7-days = 7 dní
# Context: expiry_label
server-invite-expiry-label-never = Nikdy
# Context: picker
server-invite-picker-edit-link = Upravit odkaz.
# Context: picker
server-invite-picker-friends-are-not-available-yet = Přátelé zatím nejsou k dispozici.
# Context: picker
server-invite-picker-invite = Pozvat
# Context: picker
server-invite-picker-no-eligible-channel = Žádný vhodný kanál
# Context: picker
server-invite-picker-no-friends-match-your-search = Vašemu vyhledávání neodpovídají žádní přátelé.
# Context: picker
server-invite-picker-no-friends-to-invite-yet-share-the-link-below = Zatím žádné přátele k pozvání. Sdílejte níže uvedený odkaz.
# Context: picker
server-invite-picker-or-send-a-server-invite-link-to-a-friend = Nebo pošlete příteli odkaz na pozvánku na server
# Context: picker
server-invite-picker-recipients-will-land-in = Příjemci přistanou
# Context: picker
server-invite-picker-retry = Zkuste to znovu
# Context: picker
server-invite-picker-search-for-friends = Hledat přátele
# Context: picker
server-invite-picker-sending = Odesílání…
# Context: picker
server-invite-picker-sent = Odesláno
# Context: picker
server-invite-picker-uncertain = Nejistý
# Context: picker
server-invite-picker-you-need-create-invite-permission-in-a-channel-to-create = K vytvoření pozvánky potřebujete oprávnění k vytvoření pozvánky v kanálu.
# Context: picker
server-invite-picker-your-invite-link-expires-in = Platnost vašeho odkazu s pozvánkou vyprší za
# Context: picker
server-invite-picker-your-invite-link-never-expires = Platnost vašeho odkazu s pozvánkou nikdy nevyprší.
# Context: settings
server-invite-settings-cancel = Zrušit
# Context: settings
server-invite-settings-expire-after = Vyprší po
# Context: settings
server-invite-settings-generate-a-new-link = Vygenerujte nový odkaz
# Context: settings
server-invite-settings-generating = Generování…
# Context: settings
server-invite-settings-grant-temporary-membership = Udělit dočasné členství
# Context: settings
server-invite-settings-max-number-of-uses = Maximální počet použití
# Context: settings
server-invite-settings-temporary-members-are-automatically-kicked-when-they-disconnect-unless-a = Dočasní členové jsou automaticky vyhozeni, když se odpojí, pokud jim nebyla přiřazena role
# Context: show
server-invite-show-control-how-long-this-link-lasts-and-how-many-people = Určete, jak dlouho tento odkaz trvá a kolik lidí jej může použít.
# Context: show
server-invite-show-share-a-link-so-friends-can-join-this-server = Sdílejte odkaz, aby se přátelé mohli připojit k tomuto serveru.
# Context: uses_label
server-invite-uses-label-no-limit = Bez omezení

## crates/ui/src/server_invites.rs
# Context: show
server-invites-show-active-invite-links = AKTIVNÍ ODKAZY NA POZVÁNÍ
# Context: show
server-invites-show-copied = Zkopírováno!
# Context: show
server-invites-show-copy-invite-link = Zkopírovat odkaz na pozvánku
# Context: show
server-invites-show-create-an-invite-link-to-welcome-people-to-this-server = Vytvořte odkaz s pozvánkou a přivítejte lidi na tomto serveru.
# Context: show
server-invites-show-create-invite-link = Vytvořit odkaz na pozvánku
# Context: show
server-invites-show-invite-links-paused = ODKAZY S POZVÁNKAMI POZASTAVENY
# Context: show
server-invites-show-invites = Pozvánky
# Context: show
server-invites-show-load-invites = Načíst pozvánky
# Context: show
server-invites-show-loading-invites = Načítání pozvánek…
# Context: show
server-invites-show-no-active-invite-links = Žádné aktivní odkazy na pozvánky
# Context: show
server-invites-show-pause-invites = Pozastavit pozvánky
# Context: show
server-invites-show-reload = Znovu načíst
# Context: show
server-invites-show-reload-invites = Znovu načíst pozvánky
# Context: show
server-invites-show-resume-invites = Obnovit pozvánky
# Context: show
server-invites-show-revoke-invite = Zrušit pozvánku
# Context: show
server-invites-show-updating-invites = Aktualizace pozvánek…

## crates/ui/src/server_menu.rs
# Context: header
server-menu-header-a-server-action-is-in-progress = Probíhá akce serveru.
# Context: header
server-menu-header-create-invite = Vytvořit pozvánku
# Context: header
server-menu-header-reconnect-to-manage-this-server = Chcete-li tento server spravovat, znovu se připojte.
# Context: header
server-menu-header-server-menu = Nabídka serveru
# Context: leave_item
server-menu-leave-item-leave-server = Opustit server
server-menu-copy-id-item-copy-server-id = Kopírovat ID serveru
# Context: read_item
server-menu-read-item-mark-as-read = Označit jako přečtené
# Context: all_read_item
server-menu-all-read-item-mark-all-as-read = Označit vše jako přečtené
# Context: settings_item
server-menu-settings-item-server-settings = Nastavení serveru
# Context: show
server-menu-show-are-you-sure-you-want-to-leave = Jste si jistý, že chcete opustit
# Context: show
server-menu-show-cancel = Zrušit
# Context: show
server-menu-show-close = Zavřít
# Context: show
server-menu-show-leave-server = Opustit server?
# Context: show
server-menu-show-leave-server-2 = Opustit server
# Context: show
server-menu-show-leaving = Odcházení…
# Context: show
server-menu-show-offline-preview-no-server-changes = Offline náhled · žádné změny na serveru
# Context: show
server-menu-show-you-will-not-be-able-to-rejoin-this-server-unless = Nebudete se moci znovu připojit k tomuto serveru, dokud nebudete znovu pozváni.

## crates/ui/src/server_roles.rs
# Context: display
server-roles-display-allow-anyone-to-mention-this-role = Umožněte komukoli @zmínit tuto roli
# Context: display
server-roles-display-choose-image = Vyberte Obrázek
# Context: display
server-roles-display-custom-role-color = Vlastní barva role
# Context: display
server-roles-display-default-role-color = Výchozí barva role
# Context: display
server-roles-display-display-role-members-separately-from-online-members = Zobrazte členy role odděleně od online členů
# Context: display
server-roles-display-members-use-the-color-of-their-highest-role-on-the = Členové používají barvu své nejvyšší role na seznamu rolí.
# Context: display
server-roles-display-members-with-permission-to-mention-all-roles-can-always-mention = Členové s povolením zmínit všechny role mohou tuto roli vždy zmínit.
# Context: display
server-roles-display-preparing = Připravuji...
# Context: display
server-roles-display-preview = Náhled
# Context: display
server-roles-display-remove-icon = Odebrat ikonu
# Context: display
server-roles-display-role-name = Název role
# Context: display
server-roles-display-sample-message = Ukázková zpráva
# Context: display
server-roles-display-second-gradient-color = Druhá barva přechodu
# Context: display
# Context: display
server-roles-display-upload-an-image-under-256-kib-or-choose-a-unicode = Nahrajte obrázek do 256 kB nebo zvolte emotikony Unicode. Doporučujeme alespoň 64×64 pixelů.
# Context: editor
# Context: editor
# Context: editor
# Context: editor
server-roles-editor-display = Zobrazit
# Context: editor
# Context: editor
server-roles-editor-permissions = Oprávnění
# Context: editor
# Context: editor
server-roles-editor-this-role-is-above-your-highest-role-and-is-read = Tato role je nad vaší nejvyšší rolí a je pouze pro čtení.
# Context: editor
server-roles-editor-this-role-is-managed-by-an-integration = Tato role je řízena integrací.
# Context: list
server-roles-list-create-role = Vytvořit roli
# Context: list
server-roles-list-default-permissions-everyone-applies-to-all-server-members = Výchozí oprávnění
    @všichni · platí pro všechny členy serveru
# Context: list
server-roles-list-delete-role = Smazat roli
server-roles-list-copy-role-id = Kopírovat ID role
# Context: list
# Context: list
server-roles-list-edit-role-2 = Upravit roli
# Context: list
# Context: list
server-roles-list-members-use-the-color-of-the-highest-role-they-have = Členové použijí barvu nejvyšší role, kterou mají na tomto seznamu. Přetažením rolí změníte jejich pořadí.
# Context: list
server-roles-list-move-down = Přesunout dolů
# Context: list
server-roles-list-move-up = Posunout nahoru
# Context: list
server-roles-list-role-actions = Akce rolí
# Context: list
server-roles-list-roles = Role
# Context: list
# Context: list
server-roles-list-search-roles = Hledání rolí
# Context: list
server-roles-list-unknown = Neznámý
# Context: list
server-roles-list-use-roles-to-group-your-server-members-and-assign-permissions = Použijte role k seskupení členů serveru a přiřazení oprávnění.
# Context: members
server-roles-members-add = Přidat
# Context: members
server-roles-members-add-members = Přidat členy
# Context: members
server-roles-members-back-to-role-members = Zpět na Role Members
# Context: members
server-roles-members-first-page = První stránka
# Context: members
server-roles-members-next-page = Další stránka
# Context: members
server-roles-members-remove = Odstranit
# Context: members
server-roles-members-search-members = Hledat členy
# Context: members
# Context: navigation
# Context: navigation
# Context: permissions
server-roles-permissions-search-permissions = Oprávnění k vyhledávání
# Context: save_bar
server-roles-save-bar-saving-role = Ukládání role…
# Context: show
server-roles-show-loading-roles = Načítání rolí...
# Context: show
server-roles-show-reload-roles = Znovu načíst role
# Context: show
server-roles-show-saving = Ukládání...

## crates/ui/src/server_settings.rs
# Context: channel_picker
server-settings-channel-picker-no-accessible-channels-available = Nejsou k dispozici žádné dostupné kanály.
# Context: channel_picker
server-settings-channel-picker-no-inactive-channel = Žádný neaktivní kanál
# Context: channel_picker
server-settings-channel-picker-no-system-messages-channel = Žádný kanál systémových zpráv
# Context: channel_picker
server-settings-channel-picker-none = Žádný
# Context: channel_picker
server-settings-channel-picker-unavailable-channel = Nedostupný kanál
# Context: delete_dialog
server-settings-delete-dialog-are-you-sure-you-want-to-delete = Opravdu chcete smazat?
# Context: delete_dialog
server-settings-delete-dialog-cancel = Zrušit
# Context: delete_dialog
server-settings-delete-dialog-delete = Vymazat
# Context: delete_dialog
server-settings-delete-dialog-delete-server = Smazat server
# Context: delete_dialog
server-settings-delete-dialog-deleting = Mazání…
# Context: delete_dialog
server-settings-delete-dialog-enter-server-name = Zadejte název serveru
# Context: delete_dialog
server-settings-delete-dialog-offline-preview-no-server-changes = Offline náhled · žádné změny na serveru
# Context: delete_dialog
server-settings-delete-dialog-this-action-cannot-be-undone = Tuto akci nelze vrátit zpět.
# Context: delete_server_button
server-settings-delete-server-button-delete-server = Smazat server
# Context: engagement
server-settings-engagement-activity-feed-settings = Nastavení zdroje aktivity
# Context: engagement
server-settings-engagement-all-messages = Všechny zprávy
# Context: engagement
server-settings-engagement-automatically-move-members-to-this-channel-and-mute-them-when = Automaticky přesouvat členy do tohoto kanálu a ztlumit je, když jsou nečinní déle, než je časový limit neaktivní. To nemá vliv na prohlížeče.
# Context: engagement
server-settings-engagement-configure-system-event-messages-sent-to-your-server = Nakonfigurujte zprávy systémových událostí odesílané na váš server.
# Context: engagement
server-settings-engagement-default-notification-settings = Výchozí nastavení oznámení
# Context: engagement
server-settings-engagement-display-activity-feed-in-this-server = Zobrazit zdroj aktivity na tomto serveru
# Context: engagement
server-settings-engagement-engagement = Zasnoubení
# Context: engagement
server-settings-engagement-inactive-channel = Neaktivní kanál
# Context: engagement
server-settings-engagement-inactive-timeout = Neaktivní časový limit
# Context: engagement
server-settings-engagement-manage-settings-that-help-keep-your-server-active = Spravujte nastavení, která pomáhají udržet váš server aktivní.
# Context: engagement
server-settings-engagement-only-mentions = Jen @zmínky
# Context: engagement
server-settings-engagement-server-default = Výchozí nastavení serveru
# Context: engagement
server-settings-engagement-shows-a-feed-of-activity-from-games-and-connected-apps = Zobrazuje zdroj aktivity z her a připojených aplikací na tomto serveru.
# Context: engagement
server-settings-engagement-system-messages = Systémové zprávy
# Context: engagement
server-settings-engagement-system-messages-channel = Kanál systémových zpráv
# Context: engagement
server-settings-engagement-this-is-the-channel-we-send-system-event-messages-to = Toto je kanál, do kterého posíláme zprávy o systémových událostech.
# Context: engagement
server-settings-engagement-this-will-determine-whether-members-who-have-not-explicitly-set = To určí, zda členové, kteří explicitně nenastavili svá nastavení oznámení, obdrží oznámení o každé zprávě odeslané na tento server, či nikoli.
# Context: engagement
server-settings-engagement-we-highly-recommend-setting-this-to-only-mentions-for-a = Důrazně doporučujeme nastavit toto pouze na @zmínky pro komunitní server.
# Context: label
server-settings-page-audit-log = Protokol auditu
# Context: page_body
server-settings-page-body-load-server-settings = Načíst nastavení serveru
# Context: page_body
server-settings-page-body-loading-server-settings = Načítání nastavení serveru…
# Context: page_body
server-settings-page-body-reconnect-to-load-server-settings = Chcete-li načíst nastavení serveru, znovu se připojte.
# Context: page_body
server-settings-page-body-reload-server-settings = Znovu načtěte nastavení serveru
# Context: label
server-settings-page-emoji = Emoji
# Context: label
server-settings-page-engagement = Zasnoubení
# Context: label
server-settings-page-integrations = Integrace
# Context: label
server-settings-page-invites = Pozvánky
# Context: label
server-settings-page-members = členové
# Context: label
server-settings-page-profile = Profil serveru
# Context: label
server-settings-page-roles = Role
# Context: label
server-settings-page-stickers = Samolepky
# Context: preview
server-settings-preview-established = Založeno
# Context: preview
server-settings-preview-members = členové
# Context: preview
server-settings-preview-online = Online
# Context: profile_form
server-settings-profile-form-add-up-to-5-traits-to-show-off-your-server = Přidejte až 5 vlastností, abyste ukázali zájmy a osobnost vašeho serveru.
# Context: profile_form
server-settings-profile-form-banner = Banner
# Context: profile_form
server-settings-profile-form-change-server-icon = Změnit ikonu serveru
# Context: profile_form
server-settings-profile-form-customize-how-your-server-appears-in-invite-links-and-if = Upravte, jak se váš server zobrazuje v odkazech na pozvánky a pokud je povoleno, ve zprávách Server Discovery a Announcement Channel.
# Context: profile_form
server-settings-profile-form-description = Popis
# Context: profile_form
server-settings-profile-form-how-did-your-server-get-started-why-should-people-join = Jak váš server začal? Proč by se lidé měli připojit?
# Context: profile_form
server-settings-profile-form-icon = Ikona
# Context: profile_form
server-settings-profile-form-name = Jméno
# Context: profile_form
server-settings-profile-form-preparing-icon = Ikona se připravuje…
# Context: profile_form
server-settings-profile-form-remove-icon = Odebrat ikonu
# Context: profile_form
server-settings-profile-form-remove-trait = Odstraňte vlastnost
# Context: profile_form
server-settings-profile-form-server-profile = Profil serveru
# Context: profile_form
server-settings-profile-form-tell-the-world-a-bit-about-this-server = Řekněte světu něco o tomto serveru.
# Context: profile_form
server-settings-profile-form-trait-name = Název vlastnosti
# Context: profile_form
server-settings-profile-form-traits = Vlastnosti
# Context: profile_form
server-settings-profile-form-we-recommend-an-image-of-at-least-512512 = Doporučujeme obrázek o velikosti alespoň 512×512.
# Context: save_bar
server-settings-save-bar-reconnect-to-save-changes = Chcete-li uložit změny, znovu se připojte.
# Context: save_bar
server-settings-save-bar-reload-the-server-settings-before-saving-again-your-edits-will = Před uložením znovu načtěte nastavení serveru. Vaše úpravy budou zachovány.
# Context: save_bar
server-settings-save-bar-saving-changes = Ukládání změn…
# Context: show
server-settings-show-apps = APLIKACE
# Context: show
server-settings-show-expression = VÝRAZY
# Context: show
server-settings-show-moderation = MODEROVÁNÍ
# Context: show
server-settings-show-people = LIDÉ
# Context: timeout_picker
server-settings-timeout-picker-minutes = zápis

## crates/ui/src/server_stickers.rs
# Context: dialog
server-stickers-dialog-cancel = Zrušit
# Context: dialog
server-stickers-dialog-delete-sticker = Smazat nálepku
# Context: dialog
server-stickers-dialog-description-optional = Popis (volitelné)
# Context: dialog
server-stickers-dialog-name = Jméno
# Context: dialog
server-stickers-dialog-related-emoji = Související emotikony
# Context: dialog
server-stickers-dialog-save = Uložit
# Context: show
server-stickers-show-add-custom-stickers-for-members-to-use-in-this-server = Přidejte vlastní nálepky pro členy k použití na tomto serveru. Před odesláním je kresba oříznuta a její velikost se změní na 320 × 320 pixelů.
# Context: show
server-stickers-show-by = podle
# Context: show
server-stickers-show-cancel = Zrušit
# Context: show
server-stickers-show-delete-sticker = Smazat nálepku
# Context: show
server-stickers-show-description-optional = Popis (volitelné)
# Context: show
server-stickers-show-edit = Upravit
# Context: show
server-stickers-show-for-example = Například: 🐀
# Context: show
server-stickers-show-loading = Načítání…
# Context: show
server-stickers-show-name = Jméno
# Context: show
server-stickers-show-no-custom-stickers-yet = Zatím žádné vlastní nálepky.
# Context: show
server-stickers-show-of = z
# Context: show
server-stickers-show-preparing-sticker-artwork = Příprava kresby nálepek…
# Context: show
server-stickers-show-related-emoji = Související emotikony
# Context: show
server-stickers-show-reload = Znovu načíst
# Context: show
server-stickers-show-review-sticker = Nálepka s recenzí
# Context: show
server-stickers-show-saving-changes = Ukládání změn…
# Context: show
server-stickers-show-slots-used = použité sloty
# Context: show
server-stickers-show-static-png-jpeg-and-webp-artwork-is-supported-up-to = Statická grafika PNG, JPEG a WebP je podporována až do velikosti 8 MB. Připravený PNG se musí vejít do limitu Discordu 512 kB.
# Context: show
server-stickers-show-sticker-actions = Akce nálepek
# Context: show
server-stickers-show-stickers = Samolepky
# Context: show
server-stickers-show-stickers-2 = samolepky
# Context: show
server-stickers-show-upload = Nahrát
# Context: show
server-stickers-show-upload-sticker = Nahrát nálepku
# Context: show
server-stickers-show-use-a-230-character-name-an-optional-description-up-to = Použijte název o délce 2–30 znaků, volitelný popis o délce až 100 znaků a alespoň jeden související emotikon.
# Context: show
server-stickers-show-your-stickers = Vaše nálepky

## crates/ui/src/settings.rs
# Context: account_page
settings-account-page-closes-the-offline-fixture-nothing-is-stored-for-the-preview = Zavře offline zařízení. Pro náhled se nic neukládá.
# Context: account_page
settings-account-page-display-name = Zobrazovaný název
# Context: account_page
settings-account-page-edit-profile = Upravit profil
# Context: account_page
settings-account-page-email-password-and-security = E-mail, heslo a zabezpečení
# Context: account_page
settings-account-page-managed-in-discord = Spravováno v Discordu
# Context: account_page
settings-account-page-offline-preview-synthetic-account = Offline náhled · syntetický účet
# Context: account_page
settings-account-page-removes-the-saved-login-and-clears-this-account-s-local = Odebere uložené přihlašovací údaje a vymaže místní mezipaměť a koncepty tohoto účtu.
# Context: account_page
settings-account-page-session = Zasedání
# Context: account_page
settings-account-page-signed-in-with-your-discord-account = Přihlášeni pomocí svého účtu Discord
# Context: activity_settings
settings-activity-settings-detect-running-games-and-ask-discord-to-share-them-as = Zjistěte běžící hry a požádejte Discord, aby je sdílel jako aktivitu.
# Context: activity_settings
settings-activity-settings-share-game-activity = Sdílejte herní aktivitu
# Context: activity_settings
settings-activity-enable-on-discord = Zapnout na Discordu
# Context: activity_settings
settings-activity-check-again = Zkontrolovat znovu
# Context: activity_settings
settings-activity-sharing-is-off = Sdílení aktivity je vypnuté
# Context: activity_settings
settings-activity-sharing-your-game = Sdílíte svou hru
# Context: activity_settings
settings-activity-looking = Hledání spuštěné hry
# Context: activity_settings
settings-activity-demo-detail = Ukázková aktivita, nikdy se nesdílí ani neukládá.
# Context: activity_settings
settings-activity-status-offline-preview = Offline náhled: ukázková aktivita, nikdy se nesdílí ani neukládá.
# Context: activity_settings
settings-activity-status-unconfirmed = Pouze místní náhled. Čeká se, až Discord sdílení potvrdí.
# Context: activity_settings
settings-activity-status-received = Discord vaši hru přijal, ale veřejně ji nezobrazuje.
# Context: activity_settings
settings-activity-status-listed = Discord vaši hru zobrazuje. Nastavení soukromí serverů a přátel stále platí.
# Context: activity_settings
settings-activity-status-hidden = Discord vaši hru skrývá. Zkontrolujte v Discordu Registrované hry a Sdílení aktivity.
# Context: activity_settings
settings-activity-status-missing = Discord vaši hru veřejně nezobrazil. Zkontrolujte jeho Registrované hry a nastavení sdílení na serverech.
# Context: activity_settings
settings-activity-status-sharing-off = Sdílení aktivity pro celý účet Discord je vypnuté.
# Context: activity_settings
settings-activity-status-checking = Kontroluje se nastavení sdílení aktivity na Discordu…
# Context: activity_settings
settings-activity-status-check-failed = Nastavení sdílení aktivity na Discordu se nepodařilo zkontrolovat ani změnit.
# Context: activity_settings
settings-activity-status-updating = Aktualizuje se nastavení sdílení aktivity na Discordu…
# Context: activity_settings
settings-activity-status-request-failed = Změnu nastavení se nepodařilo vyžádat. Zkuste to znovu.
# Context: activity_settings
settings-activity-current-game = Aktuální hra
# Context: activity_settings
settings-activity-now-playing = Právě hrajete!
# Context: activity_settings
settings-activity-stop-detecting-current = Není to tato hra? Přestaňte ji rozpoznávat.
# Context: activity_settings
settings-activity-reported-by-game = Hlášeno hrou přes Rich Presence.
# Context: activity_settings
settings-activity-no-game-detected = Žádná hra nebyla rozpoznána
# Context: activity_settings
settings-activity-turn-on-sharing = Pro rozpoznávání her zapněte výše Sdílet herní aktivitu.
# Context: activity_settings
settings-activity-not-seeing-your-game = Nevidíte svou hru?
# Context: activity_settings
settings-activity-add-it = Přidejte ji!
# Context: activity_settings
settings-activity-added-games = Přidané hry
# Context: activity_settings
settings-activity-no-games-added = Žádné přidané hry
# Context: activity_settings
settings-activity-hidden = Skryto. Serein tuto hru nebude rozpoznávat.
# Context: activity_settings
settings-activity-detected = Rozpoznáno automaticky
# Context: activity_settings
settings-activity-last-played-today = Naposledy hráno dnes
# Context: activity_settings
settings-activity-last-played-yesterday = Naposledy hráno včera
# Context: activity_settings
settings-activity-last-played = Naposledy hráno { $date }
# Context: activity_settings
settings-activity-restore = Obnovit
# Context: activity_settings
settings-activity-restore-hint = Znovu tuto hru rozpoznávat.
# Context: activity_settings
settings-activity-stop-detecting = Přestat rozpoznávat tuto hru
# Context: activity_settings
settings-activity-remove-game = Odebrat tuto hru
# Context: activity_settings
settings-activity-click-to-rename = Kliknutím přejmenujete
# Context: activity_settings
settings-activity-add-a-game = Přidat hru
# Context: activity_settings
settings-activity-choose-program = Vyberte spuštěný program. Serein ho zobrazí jako vaši hru, kdykoli poběží.
# Context: activity_settings
settings-activity-search-programs = Hledat spuštěné programy
# Context: activity_settings
settings-activity-reading-programs = Načítání spuštěných programů…
# Context: activity_settings
settings-activity-no-matching-programs = Neběží žádné odpovídající programy.
# Context: activity_settings
settings-activity-add-game = Přidat hru
# Context: appearance_settings
settings-appearance-settings-accent = Přízvuk
# Context: appearance_settings
# Context: appearance_settings
settings-appearance-settings-blur = Rozmazat
# Context: appearance_settings
settings-appearance-settings-choose-primary-color = Vyberte primární barvu
# Context: appearance_settings
# Context: appearance_settings
settings-appearance-settings-primary-color = Základní barva
# Context: appearance_settings
settings-appearance-settings-reset = Resetovat
# Context: appearance_settings
settings-appearance-settings-restart-serein-after-changing-this-themes-can-customize-effects-while = Po změně restartujte Serein. Motivy mohou upravovat efekty, když jsou povoleny.
# Context: appearance_settings
settings-appearance-settings-the-active-theme-brings-its-own-accent-it-takes-over = Aktivní téma přináší svůj vlastní akcent; přebírá to, když se téma používá.
# Context: appearance_settings
settings-appearance-settings-theme = Téma
# Context: appearance_settings
settings-appearance-settings-transparency = Průhlednost
# Context: appearance_settings
settings-appearance-settings-transparency-blur = Průhlednost a rozostření
# Context: appearance_settings
settings-appearance-settings-used-for-buttons-selection-and-message-highlights = Používá se pro tlačítka, výběr a zvýraznění zpráv.
# Context: appearance_settings
settings-appearance-settings-window-effects = Efekty oken
# Context: appearance_settings
settings-appearance-settings-the-system-applies-its-standard-blur-strength = Systém použije svou standardní sílu rozostření.
# Context: chat_settings
settings-chat-settings-channel-list = Seznam kanálů
# Context: chat_settings
settings-chat-settings-show-channels-you-cannot-currently-access = Zobrazit kanály, ke kterým momentálně nemáte přístup.
# Context: chat_settings
settings-chat-settings-show-hidden-channels = Zobrazit skryté kanály
# Context: chat_settings
settings-chat-settings-suggest-nitro-emojis = Navrhovat emoji vyžadující Nitro
# Context: chat_settings
settings-chat-settings-suggest-nitro-emojis-description = Nabízet animované emoji a emoji z jiných serverů v návrzích : a ve výběru i bez Nitra. Když je vypnuto, jsou skryté v návrzích a zamčené ve výběru.
# Context: close_control
settings-close-control-close-settings-esc = Zavřít nastavení (Esc)
# Context: colour_preset_settings
settings-colour-preset-settings-colour-preset = Přednastavená barva
# Context: colour_preset_settings
# Context: storage_page
settings-storage-page-clear-cache = Vymazat mezipaměť
# Context: storage_page
settings-storage-page-local-storage = Místní úložiště
# Context: storage_page
settings-storage-page-messages-and-drafts-are-cached-on-this-device-inside-bounded = Zprávy a koncepty se v tomto zařízení ukládají do mezipaměti v ohraničených souborech izolovaných na účtech. Data mezipaměti nejsou zašifrována Sereinem; uložené přihlašovací tokeny používají úložiště pověření OS.
# Context: storage_page
settings-storage-page-removes-cached-messages-and-media-drafts-and-your-login-stay = Odstraní zprávy a média z mezipaměti. Koncepty a vaše přihlášení zůstávají.
# Context: storage_page
settings-storage-page-serein-does-not-collect-telemetry-or-upload-diagnostics-discord-retains = Serein neshromažďuje telemetrii ani nenahrává diagnostiku. Discord uchovává data na straně služeb podle svých vlastních zásad.
# Context: storage_page
settings-storage-page-your-privacy = Vaše soukromí
# Context: cosmetic_settings
settings-cosmetics = Kosmetika profilu
# Context: cosmetic_settings
settings-cosmetics-decorations = Dekorace avatarů
# Context: cosmetic_settings
settings-cosmetics-decorations-description = Grafika kolem avatarů.
# Context: cosmetic_settings
settings-cosmetics-nameplates = Jmenovky
# Context: cosmetic_settings
settings-cosmetics-nameplates-description = Grafika za jmény v seznamech členů a přímých zpráv.
# Context: cosmetic_settings
settings-cosmetics-effects = Efekty profilu
# Context: cosmetic_settings
settings-cosmetics-effects-description = Animace přehrávané přes karty profilů.
# Context: cosmetic_settings
settings-cosmetics-frames = Rámečky profilu
# Context: cosmetic_settings
settings-cosmetics-frames-description = Grafika kolem karet profilů.
# Context: cosmetic_settings
settings-cosmetics-hidden-are-not-downloaded = Skrytá kosmetika se nestahuje. Mění se jen to, co zobrazuje toto zařízení.
# Context: image_cache_settings
settings-image-cache = Mezipaměť obrázků
# Context: image_cache_settings
settings-image-cache-media = Mezipaměť médií
# Context: image_cache_settings
settings-image-cache-media-description = Avatary, bannery, náhledy a nálepky.
# Context: image_cache_settings
settings-image-cache-artwork = Mezipaměť sdílené grafiky
# Context: image_cache_settings
settings-image-cache-artwork-description = Emoji, odznaky, štítky serverů, ikony rolí, dekorace avatarů a jmenovky. Ukládají se zvlášť, aby je velká média nikdy nevytlačila.
# Context: image_cache_settings
settings-image-cache-usage = Využito { $used } z { $limit }.
# Context: image_cache_settings
settings-image-cache-usage-unavailable = Využití se zobrazí po načtení obrázků.
# Context: image_cache_settings
settings-image-cache-clear = Vymazat
# Context: image_cache_settings
settings-image-cache-clear-description = Hned odstraní tyto stažené obrázky. Zprávy, koncepty a přihlášení zůstanou.
# Context: image_cache_settings
settings-image-cache-retention = Odstranit nepoužívané obrázky po
# Context: image_cache_settings
settings-image-cache-retention-description = Obrázky v mezipaměti, které se tak dlouho nezobrazí, se smažou z disku.
# Context: image_cache_settings
settings-image-cache-days =
    { $count ->
        [one] { $count } dni
        [few] { $count } dnech
       *[other] { $count } dnech
    }

## crates/ui/src/slash_commands.rs
# Context: argument
slash-commands-argument-attachment-arguments-are-not-supported-yet = Argumenty příloh zatím nejsou podporovány.
slash-commands-argument-choose-files = Vybrat soubory
slash-commands-argument-file-optional = Nepovinné
slash-commands-argument-remove-file = Odebrat soubor
timeline-message-actions-apps = Aplikace
user-menu-contents-apps = Aplikace
slash-commands-argument-choose-file = Vyber soubor k připojení.
# Context: argument
slash-commands-argument-choose = Vybrat…
# Context: argument
slash-commands-argument-false = Ne
# Context: argument
slash-commands-argument-id-or-choose = ID nebo vybrat…
# Context: argument
slash-commands-argument-not-set = Není nastaveno
# Context: argument
slash-commands-argument-true = Ano
# Context: argument
slash-commands-argument-unavailable = Není k dispozici
# Context: composer
slash-commands-composer-choose-a-different-command = zvolte jiný příkaz
# Context: composer
slash-commands-composer-command-unavailable-your-arguments-are-kept = Příkaz nedostupný. Vaše argumenty jsou zachovány.
# Context: footer
slash-commands-footer-refresh-application-commands = Obnovit příkazy aplikace
# Context: list
slash-commands-list-loading-application-commands = Načítání příkazů aplikací…

## crates/ui/src/stickers.rs
# Context: message
stickers-message-from-an-unavailable-server = Tato nálepka pochází ze serveru, který je jen pro pozvané nebo není dostupný.
# Context: message
stickers-message-loading-sticker-details = Načítání podrobností nálepky…
# Context: message
stickers-message-retry-sticker-details = Zkuste znovu podrobnosti nálepky
# Context: message
stickers-message-sticker = nálepka
# Context: message
stickers-message-sticker-details-unavailable = Podrobnosti nálepky nejsou k dispozici.
# Context: message
stickers-message-this-is-a = Toto je a
# Context: message
stickers-message-view-more-stickers = Zobrazit další samolepky
# Context: show
stickers-show-loading-sticker-packs = Načítání balíčků nálepek…
# Context: show
stickers-show-nitro-is-required-to-use-this-sticker-outside-its-server = Nitro je povinen používat tuto nálepku mimo svůj server.
# Context: show
stickers-show-no-stickers-found = Nebyly nalezeny žádné nálepky.
# Context: show
stickers-show-showing-the-first-500-stickers-search-to-narrow-the-results = Zobrazuje se prvních 500 nálepek. Vyhledávání zúžit výsledky.
# Context: show
stickers-show-this-server-has-no-stickers-yet = Tento server zatím nemá žádné nálepky.
# Context: show
stickers-show-this-sticker-is-unavailable-with-the-current-connection-or-permissions = Tato nálepka není s aktuálním připojením nebo oprávněními k dispozici.

## crates/ui/src/switcher.rs
# Context: show
switcher-show-close = Zavřít
# Context: show
switcher-show-conversations-and-friends = Rozhovory a přátelé
# Context: show
switcher-show-finish-composing-text-before-opening-or-closing = Dokončete skládání textu před otevřením nebo zavřením.
# Context: show
switcher-show-no-conversations-or-friends-match = Žádné konverzace ani přátelé se neshodují
# Context: show
switcher-show-results = Výsledky
# Context: show
switcher-show-try-a-channel-server-or-person-name = Zkuste jméno kanálu, serveru nebo osoby.
# Context: show
switcher-show-where-would-you-like-to-go = kam bys chtěl jít?

## crates/ui/src/theme_editor.rs
# Context: appearance_switch
theme-editor-appearance-switch-colors-and-opacity-are-saved-separately-for-dark-and-light = Barvy a krytí jsou uloženy odděleně pro tmavý a světlý vzhled.
# Context: appearance_switch
theme-editor-appearance-switch-dark = Tmavý
# Context: appearance_switch
theme-editor-appearance-switch-editing = Editace
# Context: appearance_switch
theme-editor-appearance-switch-light = Světlý
# Context: color_input
theme-editor-color-input-use-rrggbb-or-rrggbbaa = Použijte #RRGGBB nebo #RRGGBBAA
# Context: color_override
theme-editor-color-override-reset = Resetovat
# Context: color_override
theme-editor-color-override-use-rrggbb-or-rrggbbaa = Použijte #RRGGBB nebo #RRGGBBAA.
# Context: color_override
theme-editor-color-override-use-the-default-color-for-this-appearance = Pro tento vzhled použijte výchozí barvu
# Context: cover_card
theme-editor-cover-card-automatic-preview = Automatický náhled
# Context: cover_card
theme-editor-cover-card-choose-cover = Vyberte kryt
# Context: cover_card
theme-editor-cover-card-custom-cover = Kryt na zakázku
# Context: cover_card
theme-editor-cover-card-png-or-jpeg-up-to-2-mib-this-image-does = PNG nebo JPEG, až 2 MiB. Tento obrázek nemění pozadí chatu.
# Context: cover_card
theme-editor-cover-card-remove = Odstranit
# Context: cover_card
theme-editor-cover-card-replace-cover = Vyměňte kryt
# Context: description
theme-editor-description-direct-messages-and-channel-navigation = Přímé zprávy a navigace kanálů
# Context: description
theme-editor-description-the-area-around-the-message-box = Oblast kolem pole zprávy
# Context: description
theme-editor-description-the-conversation-timeline = Historie konverzace
# Context: description
theme-editor-description-the-left-server-rail = Levý panel serverů
# Context: description
theme-editor-description-the-member-and-search-pane-on-the-right = Panel členů a vyhledávání vpravo
# Context: description
theme-editor-description-window-title-and-conversation-header = Název okna a záhlaví konverzace
# Context: image_card
theme-editor-image-card-background-image = Obrázek na pozadí
# Context: image_card
theme-editor-image-card-choose-image = Vyberte obrázek
# Context: image_card
theme-editor-image-card-no-image-selected = Nebyl vybrán žádný obrázek
# Context: image_card
theme-editor-image-card-pixels = pixelů
# Context: image_card
theme-editor-image-card-png-or-jpeg-up-to-2-mib = PNG nebo JPEG, až 2 MiB
# Context: image_card
theme-editor-image-card-remove = Odstranit
# Context: image_card
theme-editor-image-card-replace-image = Nahradit obrázek
# Context: label
theme-editor-label-member-list = Seznam členů
# Context: label
theme-editor-label-message-input-area = Oblast pro zadávání zpráv
# Context: label
theme-editor-label-message-list = Seznam zpráv
# Context: label
theme-editor-label-people-channels = Lidé a kanály
# Context: label
theme-editor-label-server-list = Seznam serverů
# Context: label
theme-editor-label-top-bars = Horní panely
# Context: metric_label
theme-editor-metric-label-reset = Resetovat
# Context: metric_label
theme-editor-metric-label-use-the-built-in-value = Použijte vestavěnou hodnotu
# Context: section_controls
theme-editor-section-controls-0-shows-the-image-100-is-a-solid-section-color = 0 % ukazuje obrázek. 100 % je plná barva sekce.
# Context: section_controls
theme-editor-section-controls-selected-section = Vybraná sekce
# Context: section_controls
theme-editor-section-controls-surface-opacity = Neprůhlednost povrchu
# Context: show
theme-editor-show-additional-colors-app-controls-and-sharing-details = Další barvy, ovládací prvky aplikace a podrobnosti o sdílení.
# Context: show
theme-editor-show-advanced = Moderní
# Context: show
theme-editor-show-app-background = Pozadí aplikace
# Context: show
# Context: show
theme-editor-show-blend-two-colors-behind-the-app-s-surfaces = Smíchejte dvě barvy za povrchy aplikace.
# Context: show
theme-editor-show-blur = Rozmazat
# Context: show
theme-editor-show-card-cover = Kryt karty
# Context: show
theme-editor-show-choose-an-image-to-adjust-the-top-bar-lists-and = Vyberte obrázek pro úpravu horní lišty, seznamů a oblasti zpráv.
# Context: show
theme-editor-show-choose-the-image-shown-on-your-theme-card-in-themes = Vyberte obrázek zobrazený na kartě motivu v Tématech.
# Context: show
theme-editor-show-click-a-swatch-to-choose-a-color-or-enter-its = Klepnutím na políčko vyberte barvu nebo zadejte její hexadecimální hodnotu.
# Context: show
theme-editor-show-conversation-colors = Barvy konverzace
# Context: show
theme-editor-show-created-by = Vytvořil
# Context: show
theme-editor-show-creator-name-is-required = Jméno tvůrce je povinné.
# Context: show
theme-editor-show-export-theme = Export motivu
# Context: show
theme-editor-show-fill-area = Vyplňte oblast
# Context: show
theme-editor-show-fit-entire-image = Přizpůsobit celý obrázek
# Context: show
theme-editor-show-how-your-theme-appears-in-the-gallery = Jak se váš motiv zobrazuje v galerii.
# Context: show
theme-editor-show-image-opacity = Neprůhlednost obrazu
# Context: show
# Context: show
theme-editor-show-license = Licence
# Context: show
theme-editor-show-license-and-version-are-required = Vyžaduje se licence a verze.
# Context: show
theme-editor-show-more-colors = Více barev
# Context: show
theme-editor-show-only-share-images-you-own-or-have-permission-to-use = Sdílejte pouze obrázky, které vlastníte nebo máte oprávnění k použití. Ponechte požadovanou atribuci.
# Context: show
theme-editor-show-override-the-default-appearance-setting-for-this-theme = Přepsat výchozí nastavení vzhledu pro tento motiv.
# Context: show
theme-editor-show-requires-transparency-blur-in-appearance-then-an-app-restart = Vyžaduje průhlednost a rozmazání ve vzhledu a poté restartování aplikace.
# Context: show
theme-editor-show-section-opacity = Neprůhlednost sekce
# Context: show
theme-editor-show-select-an-area-then-choose-how-much-of-the-image = Vyberte oblast a poté zvolte, jak velká část obrázku bude prosvítat.
# Context: show
theme-editor-show-sharing-export = Sdílení a export
# Context: show
theme-editor-show-source-url = URL zdroje
# Context: show
theme-editor-show-text-spacing-corners = Text, mezery a rohy
# Context: show
theme-editor-show-the-license-and-version-are-required-a-source-url-is = Licence a verze jsou povinné. Zdrojová adresa URL je pro místní motivy volitelná.
# Context: show
theme-editor-show-theme-details = Detaily tématu
# Context: show
theme-editor-show-theme-name = Název motivu
# Context: show
theme-editor-show-theme-name-is-required = Název motivu je povinný.
# Context: show
theme-editor-show-these-settings-apply-to-dark-and-light-appearances = Tato nastavení platí pro tmavé a světlé vzhledy.
# Context: show
theme-editor-show-this-older-theme-uses-its-original-image-placement = Toto starší téma využívá své původní umístění obrázku.
# Context: show
theme-editor-show-transparency = Průhlednost
# Context: show
theme-editor-show-transparency-blur = Průhlednost a rozostření
# Context: show
theme-editor-show-use-a-gradient = Použijte přechod
# Context: show
theme-editor-show-use-a-valid-https-source-url-or-leave-this-blank = Použijte platnou adresu URL zdroje HTTPS nebo ponechte toto pole prázdné.
# Context: show
theme-editor-show-use-image-across-the-app = Použijte obrázek v celé aplikaci
# Context: show
theme-editor-show-use-one-image-behind-your-conversations-and-sidebars = Použijte jeden obrázek za konverzacemi a postranními panely.
# Context: show
theme-editor-show-use-rrggbb-or-rrggbbaa = Použijte #RRGGBB nebo #RRGGBBAA.
# Context: show
theme-editor-show-version = Verze
# Context: show
theme-editor-show-window-effects = Efekty oken
# Context: show
theme-editor-show-window-gradient = Přechod okna
# Context: show
theme-editor-show-your-primary-color-in-appearance-takes-precedence-over-this-accent = Vaše primární barva ve Vzhledu má přednost před tímto akcentem.
# Context: show
theme-editor-show-the-system-applies-its-standard-blur-strength = Systém použije svou standardní sílu rozostření.
# Context: key
theme-editor-tab-advanced = Moderní
# Context: key
theme-editor-tab-background = Pozadí
# Context: key
theme-editor-tab-basics = Základy
# Context: key
theme-editor-tab-colors = Barvy
# Context: toolbar
theme-editor-toolbar-back = Zpět
# Context: toolbar
theme-editor-toolbar-preview-in-app = Náhled v aplikaci
# Context: toolbar
theme-editor-toolbar-save-and-apply = Uložit a použít
# Context: toolbar
theme-editor-toolbar-unsaved-changes = Neuložené změny
# Context: toolbar
theme-editor-toolbar-working = Pracovní…

## crates/ui/src/thread_create.rs
# Context: show
thread-create-show-cancel = Zrušit
# Context: show
thread-create-show-create = Vytvořit
# Context: show
thread-create-show-create-thread = Vytvořit vlákno
# Context: show
thread-create-show-everyone-who-can-see-this-channel-can-see-the-thread = Každý, kdo vidí tento kanál, může vidět vlákno.
# Context: show
thread-create-show-the-selected-message-starts-the-thread-everyone-who-can-see = Vybraná zpráva zahájí vlákno. Každý, kdo vidí tento kanál, může vidět vlákno.
# Context: show
thread-create-show-thread-name = Název vlákna

## crates/ui/src/timeline.rs
# Context: channel_welcome
timeline-channel-welcome-this-is-the-beginning-of-the-conversation = Toto je začátek rozhovoru.
# Context: deleted_message_actions
timeline-deleted-message-actions-remove-message = Odebrat zprávu
# Context: deleted_message_actions
timeline-deleted-message-actions-toggle-deleted-highlight = Přepněte Odstraněné zvýraznění
# Context: loading_messages
timeline-loading-messages-loading-messages = Načítání zpráv
# Context: message_actions
timeline-message-actions-copy = Kopírovat
# Context: message_actions
timeline-message-actions-copy-message-id = Kopírovat ID zprávy
# Context: message_actions
timeline-message-actions-copy-message-link = Kopírovat odkaz na zprávu
# Context: message_actions
timeline-message-actions-create-thread = Vytvořit vlákno
# Context: message_actions
timeline-message-actions-delete-message = Smazat zprávu
# Context: message_actions
timeline-message-actions-remove-all-embeds = Odebrat veškerý vložený obsah
# Context: message_actions
timeline-message-actions-remove-embeds-title = Opravdu?
# Context: message_actions
timeline-message-actions-remove-embeds-body = Tím se pro všechny odebere veškerý vložený obsah této zprávy.
# Context: message_actions
timeline-message-actions-remove-embeds-shift-note = Podržením Shift při odebírání vloženého obsahu přeskočíte toto potvrzení.
# Context: message_actions
timeline-message-actions-remove-embeds-unavailable = Odebírání vloženého obsahu není k dispozici.
# Context: message_actions
timeline-message-actions-edit-message = Upravit zprávu
# Context: message_actions
timeline-message-actions-extensions = Rozšíření
# Context: menu
extensions-ui-menu-group-user = Uživatel
# Context: menu
extensions-ui-menu-group-conversation = Konverzace
# Context: message_actions
timeline-message-actions-forward = Přeposlat
# Context: message_actions
timeline-message-actions-mark-read-through-here = Označit jako přečtené až sem
# Context: message_actions
timeline-message-actions-mark-unread = Označit jako nepřečtené
# Context: message_actions
timeline-message-actions-pin-message = Připnout zprávu
# Context: message_actions
timeline-message-actions-reply = Odpovědět
timeline-message-actions-translate = Přeložit (otevře prohlížeč)
# Context: message_actions
timeline-message-actions-unpin-message = Odepnout zprávu
# Context: message_actions
timeline-message-actions-view-reactions = Zobrazit reakce
# Context: present_control
timeline-present-control-jump-to-present = Přejít do současnosti
# Context: present_control
timeline-present-control-new-messages-below-jump-to-present = Níže jsou nové zprávy · přejít na nejnovější
# Context: present_control
timeline-present-control-new-messages =
    { $count ->
        [one] { $count } nová zpráva
        [few] { $count } nové zprávy
       *[other] { $count } nových zpráv
    }
# Context: show_system
timeline-show-system-open-this-channels-threads = Otevřít vlákna tohoto kanálu
# Context: show_system
timeline-show-system-see-all = . Zobrazit vše
# Context: show_with_scroll
timeline-show-with-scroll-application-interaction-pending = Čeká se na interakci s aplikací…
# Context: show_with_scroll
timeline-show-with-scroll-click-to-see-attachment = Kliknutím zobrazíte přílohu
# Context: show_with_scroll
timeline-show-with-scroll-deleted-message-had-no-text = [Smazaná zpráva neobsahovala žádný text]
# Context: show_with_scroll
timeline-show-with-scroll-dismiss-message = Zavřít zprávu
# Context: show_with_scroll
timeline-show-with-scroll-display-limited-copy-message-for-the-full-text = Omezené zobrazení · Zkopírujte zprávu pro celý text
# Context: show_with_scroll
timeline-show-with-scroll-edited = (upraveno)
# Context: show_with_scroll
timeline-show-with-scroll-forwarded = ↪ Přeposláno
# Context: show_with_scroll
# Context: show_with_scroll
timeline-show-with-scroll-history-is-not-available-yet-use-reload-to-try-again = Historie zatím není k dispozici. Použijte Znovu načíst a zkuste to znovu.
# Context: show_with_scroll
timeline-show-with-scroll-loading-messages = Načítání zpráv…
# Context: show_with_scroll
timeline-show-with-scroll-message-deleted = Zpráva smazána
# Context: show_with_scroll
timeline-show-with-scroll-message-blocked = Blokovaná zpráva
# Context: show_with_scroll
timeline-show-with-scroll-message-history-is-unavailable-with-current-permission-information = Historie zpráv není s aktuálními informacemi o oprávnění k dispozici.
# Context: show_with_scroll
timeline-show-with-scroll-no-messages-yet-start-the-conversation-below = Zatím žádné zprávy. Začněte konverzaci níže.
# Context: show_with_scroll
timeline-show-with-scroll-only-you-can-see-this = Toto můžete vidět pouze vy •
# Context: show_with_scroll
timeline-show-with-scroll-open-in-discord = Otevřít v Discordu
# Context: show_with_scroll
timeline-show-with-scroll-reveal-spoiler-media = Odhalte spoilerová média
# Context: show_with_scroll
timeline-show-with-scroll-view-original-message = Zobrazit původní zprávu
# Context: show_with_scroll
timeline-show-with-scroll-wait-for-readable-current-message-history = Počkejte na čitelnou aktuální historii zpráv
# Context: show_with_scroll
timeline-show-with-scroll-you-cannot-view-this-conversation = Tuto konverzaci nemůžete zobrazit.
# Context: starter_row
timeline-starter-row-thread-started-from-this-message = Vlákno začalo od této zprávy
# Context: unread_banner
timeline-unread-banner-unread-messages = Nepřečtené zprávy
# Context: unread_banner
timeline-unread-banner-mark-as-read = Označit jako přečtené
# Context: unread_banner
timeline-unread-banner-jump-to-unread = Přejít na nepřečtené

## crates/ui/src/toasts.rs
# Context: show
toasts-show-dismiss = Zavřít

## crates/ui/src/updates.rs
# Context: shows_update_banner
updates-shows-update-banner-on-top = nahoře
# Context: shows_update_banner
updates-shows-update-banner-restart-to-update = Pro aktualizaci restartujte
# Context: shows_update_banner
updates-shows-update-banner-update-available = Aktualizace k dispozici
# Context: shows_update_banner
updates-shows-update-banner-updating = Aktualizace…
# Context: update_banner
updates-update-banner-dismiss-update = Zavřít aktualizaci
# Context: update_settings
updates-update-settings-auto-update = Automatická aktualizace
# Context: update_settings
updates-update-settings-check-for-updates = Zkontrolujte aktualizace
# Context: update_settings
updates-update-settings-copied = Zkopírováno
# Context: update_settings
updates-update-settings-copy = Kopírovat
# Context: update_settings
updates-update-settings-copy-command = Kopírovat příkaz
# Context: update_settings
updates-update-settings-copy-system-and-client-environment-details-formatted-for-github-issue = Zkopírujte podrobnosti o systému a prostředí klienta ve formátu pro hlášení problémů GitHubu.
# Context: update_settings
updates-update-settings-could-not-load-or-save-update-preferences-changes-may-not = Nelze načíst nebo uložit předvolby aktualizace. Změny nemusí přežít restart.
# Context: update_settings
updates-update-settings-download-update = Stáhnout aktualizaci
# Context: update_settings
updates-update-settings-download-updates-in-the-background-restart-when-you-are-ready = Stahujte aktualizace na pozadí. Restartujte, až budete připraveni. Serein stále kontroluje při spuštění a pravidelně, když je vypnutý.
# Context: update_settings
updates-update-settings-early-builds-with-the-newest-changes-nightly-releases-can-be = Brzy staví s nejnovějšími změnami. Noční vydání může být méně spolehlivé.
# Context: update_settings
updates-update-settings-finish-the-current-update-before-checking-again = Před další kontrolou dokončete aktuální aktualizaci.
# Context: update_settings
updates-update-settings-flatpak-manages-updates-via-its-repository-run-flatpak-update-or = Flatpak spravuje aktualizace prostřednictvím svého úložiště. Spusťte `flatpak update` nebo použijte GNOME Software / KDE Discover k instalaci nových vydání.
# Context: update_settings
updates-update-settings-in-app-installation-requires-a-macos-or-windows-release-package = Instalace v aplikaci vyžaduje balíček vydání pro macOS nebo Windows nebo Linux x86-64 AppImage. Ostatní instalace Linuxu používají svého správce balíčků.
# Context: update_settings
updates-update-settings-issue-diagnostics = Diagnostika problému
# Context: update_settings
updates-update-settings-nightly = Noční
# Context: update_settings
updates-update-settings-package-manager-updates = Aktualizace správce balíčků
# Context: update_settings
updates-update-settings-preferences = Předvolby
# Context: update_settings
updates-update-settings-production = Stabilní
# Context: update_settings
updates-update-settings-published-stable-releases-switching-channels-never-installs-an-older-ver = Zveřejněná stabilní vydání. Přepínání kanálů nikdy nenainstaluje starší verzi.
# Context: update_settings
updates-update-settings-release-channel = Uvolněte kanál
# Context: update_settings
updates-update-settings-restart-to-update = Pro aktualizaci restartujte
# Context: update_settings
updates-update-settings-serein-was-installed-via-your-distribution-run-this-in-a = Serein byl nainstalován prostřednictvím vaší distribuce. Spusťte to v terminálu pro aktualizaci.
# Context: update_settings
updates-update-settings-save-diagnostics = Uložit diagnostiku
# Context: update_settings
updates-update-settings-support-diagnostics = Podpora a diagnostika
# Context: update_settings
updates-update-settings-copy-recent-lines = Kopírovat poslední řádky
# Context: update_settings
updates-update-settings-diagnostic-log = Diagnostický protokol
# Context: update_settings
updates-update-settings-log-errors = Chyby
# Context: update_settings
updates-update-settings-log-events = Chyby, varování a události
# Context: update_settings
updates-update-settings-log-everything = Vše (podrobně)
# Context: update_settings
updates-update-settings-log-off = Vypnuto
# Context: update_settings
updates-update-settings-log-warnings = Chyby a varování
# Context: update_settings
updates-update-settings-open-folder = Otevřít složku
# Context: update_settings
updates-update-settings-the-log-folder-could-not-be-written = Složku protokolu se nepodařilo zapsat. Zkontrolujte složku dat Serein a zkuste to znovu.
# Context: update_settings
updates-update-settings-timings-stages-and-failures-in-one-local-file-no-account-channel-or = Časy, fáze a selhání v jednom místním souboru protokolu. Údaje o účtu, kanálech, zprávách a přihlašovací údaje se nikdy nezapisují a nic se neodesílá.
# Context: update_log
updates-update-log-in-this-update = V této aktualizaci
# Context: update_settings
updates-update-settings-update-checks-are-disabled-in-debug-builds = Kontroly aktualizací jsou v ladicích sestaveních zakázány.

## crates/ui/src/user_menu.rs
# Context: contents
user-menu-contents-add-friend-nickname = Přidat přezdívku přítele
# Context: contents
user-menu-contents-add-note-subtext = Vidíte jen vy
user-menu-contents-add-note = Přidat poznámku
# Context: contents
user-menu-contents-block = Blok
# Context: contents
user-menu-contents-close-dm = Zavřít DM
user-menu-contents-remove-from-group = Odebrat ze skupiny
# Context: contents
user-menu-contents-edit-friend-nickname = Upravit přezdívku přítele
# Context: contents
user-menu-contents-mention = Zmínka
# Context: contents
user-menu-contents-mute-conversation = Ztlumit konverzaci
# Context: contents
# Context: contents
# Context: contents
user-menu-contents-pin-dm = Připnout soukromou zprávu
# Context: contents
# Context: contents
# Context: contents
user-menu-contents-profile = Profil
# Context: contents
# Context: contents
user-menu-contents-roles = Role
# Context: contents
user-menu-contents-unblock = Odblokovat
# Context: contents
user-menu-contents-unmute-conversation = Zrušit ztlumení konverzace
# Context: contents
user-menu-contents-unpin-dm = Odepnout soukromou zprávu

## crates/ui/src/verification.rs
# Context: show
verification-show-cancel = Zrušit
# Context: show
verification-show-complete-the-check-to-join-this-server = Chcete-li se připojit k tomuto serveru, proveďte zaškrtnutí.
# Context: show
verification-show-complete-the-check-to-send-this-friend-request = Dokončete zaškrtnutí pro odeslání této žádosti o přátelství.
# Context: show
verification-show-discord-requires-a-security-check-before-you-can-add-this = Před přidáním této osoby vyžaduje Discord bezpečnostní kontrolu.
# Context: show
verification-show-discord-requires-a-security-check-before-you-can-join = Discord vyžaduje bezpečnostní kontrolu, než se budete moci připojit.
# Context: show
verification-show-loading-verification = Načítání ověření…
# Context: show
verification-show-offline-preview-no-verification-service-is-contacted = Offline náhled · není kontaktována žádná ověřovací služba.
# Context: show
verification-show-one-quick-check = Jedna rychlá kontrola
# Context: show
verification-show-verification-required = Vyžaduje se ověření
# Context: show
verification-show-verify = Ověřte
# Context: show
verification-show-safer-in-the-official-discord-app = Bezpečnější je dokončit tuto kontrolu v oficiální aplikaci Discord. Po kontrole vyřešené v Sereinu může Discord u novějších účtů vyžadovat ověření telefonního čísla.
# Context: show
verification-show-open-discord = Otevřít Discord

## crates/ui/src/video.rs
# Context: show_player
video-show-player-a-download-is-already-active = Stahování je již aktivní
# Context: show_player
video-show-player-cancel = Zrušit
# Context: show_player
video-show-player-downloads-are-disabled-for-synthetic-attachments = U syntetických příloh je stahování zakázáno
# Context: show_player
video-show-player-pause = Pauza
# Context: show_player
video-show-player-play = Hrát
# Context: show_player
video-show-player-replay = Přehrát znovu
# Context: show_player
video-show-player-resume = Resumé
# Context: show_player
video-show-player-retry = Zkuste to znovu
# Context: show_player
video-show-player-seek-video = Hledat video
# Context: show_player
video-show-player-video = video
# Context: show_player
video-show-player-video-volume = Hlasitost videa
video-show-player-mute = Ztlumit
video-show-player-unmute = Zrušit ztlumení

## crates/ui/src/voice.rs
# Context: call_bar
voice-call-bar-call-in-progress = Probíhá hovor
# Context: call_bar
voice-call-bar-incoming-call = Příchozí hovor…
# Context: call_bar
voice-call-bar-join-call = Připojte se k hovoru
# Context: call_bar
voice-call-bar-reconnect-to-refresh-call = Pro obnovení hovoru se znovu připojte
# Context: call_controls
voice-call-controls-disconnect = Odpojit
# Context: call_controls
voice-call-controls-dismiss-call = Zrušit hovor
# Context: call_controls
voice-call-controls-leaving-is-unavailable-in-the-offline-preview = Opuštění není v offline náhledu dostupné.
# Context: call_failure
voice-call-failure-copy-failure-reason = Důvod selhání kopírování
# Context: camera_settings_content
voice-camera-settings-content-camera-capture-is-unavailable-on-this-platform = Snímání fotoaparátem není na této platformě dostupné.
# Context: camera_settings_content
voice-camera-settings-content-camera-device = Zařízení fotoaparátu
# Context: camera_settings_content
voice-camera-settings-content-changing-devices-stops-your-camera-and-takes-effect-the-next = Změna zařízení zastaví fotoaparát a projeví se při příštím zapnutí.
# Context: camera_settings_content
voice-camera-settings-content-refresh-cameras = Obnovte fotoaparáty
# Context: device_combo
voice-device-combo-device-unavailable = Zařízení není k dispozici
# Context: device_combo
voice-device-default = Výchozí nastavení systému
# Context: frame
voice-frame-open-voice = Otevřený hlas
# Context: labels
voice-labels-choose-camera = Vyberte fotoaparát
# Context: live_badge
voice-live-badge-live = ŽIVĚ
# Context: live_badge
voice-live-badge-live-2 = Živě
# Context: live_badge
voice-live-badge-streaming = Streamuje
# Context: microphone_preview_controls
voice-microphone-preview-controls-hear-yourself-through-your-selected-speakers-use-headphones-to-avoid = Poslouchejte se prostřednictvím vybraných reproduktorů. Používejte sluchátka, abyste se vyhnuli zpětné vazbě.
# Context: microphone_preview_controls
voice-microphone-preview-controls-input-level = Vstupní úroveň
# Context: microphone_preview_controls
voice-microphone-preview-controls-leave-the-call-to-test-your-microphone-locally = Opusťte hovor a otestujte svůj mikrofon lokálně.
# Context: microphone_preview_controls
voice-microphone-preview-controls-microphone-test = Test mikrofonu
# Context: microphone_preview_controls
voice-microphone-preview-controls-start-testing = Začněte testovat
# Context: microphone_preview_controls
voice-microphone-preview-controls-stop-testing = Přestaňte testovat
# Context: mute_toggle
voice-mute-toggle-applies-to-your-next-call = platí pro váš příští hovor.
# Context: mute_toggle
voice-mute-toggle-controls-are-unavailable-in-this-build-or-preview = Ovládací prvky nejsou v tomto sestavení nebo náhledu dostupné.
# Context: mute_toggle
voice-mute-toggle-deafen = Ohlušit
# Context: mute_toggle
voice-mute-toggle-mute = Ztlumit
# Context: mute_toggle
voice-mute-toggle-speaking-is-unavailable-in-this-channel = V tomto kanálu nelze mluvit.
# Context: mute_toggle
voice-mute-toggle-undeafen = Zapnout zvuk
# Context: mute_toggle
voice-mute-toggle-unmute = Zrušit ztlumení
# Context: mute_toggle_with_settings
voice-mute-toggle-with-settings-input-settings = Nastavení vstupu
# Context: mute_toggle_with_settings
voice-mute-toggle-with-settings-output-settings = Nastavení výstupu
# Context: stream_audio_controls
voice-stream-audio-controls-mute-stream-audio = Ztlumit streamovaný zvuk
# Context: stream_audio_controls
voice-stream-audio-controls-stream-volume = Hlasitost streamu
# Context: stream_tile
voice-stream-tile-stream-audio = Streamujte zvuk
# Context: stream_tile
voice-stream-tile-stream-muted = Stream ztlumen
# Context: voice_audio_controls
voice-voice-audio-controls-microphone = Mikrofon
# Context: voice_audio_controls
voice-voice-audio-controls-microphone-unavailable-a-choose-another-input-you-are-still-connected = Mikrofon není k dispozici. Vyberte jiný vstup. Jste stále připojeni.
# Context: voice_audio_controls
voice-voice-audio-controls-refresh-devices = Obnovit zařízení
# Context: voice_audio_controls
voice-voice-audio-controls-reset-levels = Resetovat úrovně
# Context: voice_audio_controls
voice-voice-audio-controls-speakers = Reproduktory
# Context: voice_card_section
voice-voice-card-section-camera-settings = Nastavení fotoaparátu
# Context: voice_card_section
voice-voice-card-section-disconnect = Odpojit
# Context: voice_card_section
voice-voice-card-section-dismiss-call = Zrušit hovor
# Context: voice_card_section
voice-voice-card-section-reconnect-attempt = { $reason } · pokus { $attempt } z { $total }
# Context: voice_card_section
voice-voice-card-section-reconnecting = Znovu se připojuji…
voice-connection-title = Připojení
voice-connection-ping-value = { $millis } ms
voice-connection-ping-pending = Čekání na první ping…
voice-connection-average-ping = Průměrný ping: { $value }
voice-connection-last-ping = Poslední ping: { $value }
voice-connection-ping-description = Doba odezvy k signalizačnímu serveru hlasu.
# Context: voice_card_section
voice-voice-card-section-microphone-unavailable-a-still-connected-choose-another-input-in-audio = Mikrofon není k dispozici · stále připojen. V nastavení zvuku vyberte jiný vstup.
# Context: voice_channel_button
voice-voice-channel-button-connected = , připojeno
# Context: voice_channel_button
voice-voice-channel-button-voice-channel = hlasový kanál
# Context: voice_channel
voice-voice-channel-last-known-participants-a-reconnect-to-refresh = Poslední známí účastníci · znovu se připojte k obnovení
# Context: voice_channel
voice-voice-channel-no-one-s-here-yet = Nikdo tu ještě není
# Context: voice_channel
voice-voice-channel-participant-list-unavailable-while-disconnected = Při odpojení není seznam účastníků dostupný
# Context: voice_channel
voice-voice-channel-participant-list-unavailable-with-the-current-access = Seznam účastníků není s aktuálním přístupem k dispozici.
# Context: voice_participant
voice-voice-participant-deafened = Ohlušený
# Context: voice_participant
voice-voice-participant-deafened-by-server = Ohlušen serverem
# Context: voice_participant_menu
voice-voice-participant-menu-mute = Ztlumit
# Context: voice_participant_menu
voice-voice-participant-menu-reset-volume = Resetovat hlasitost
voice-server-mute = Ztlumit na serveru
voice-move-to = Přesunout do
voice-disconnect-member = Odpojit
# Context: voice_participant_menu
voice-voice-participant-menu-silence-this-person-on-this-device-only-nobody-else-is = Ztišit tuto osobu pouze na tomto zařízení. Nikdo jiný není ovlivněn.
# Context: voice_participant_menu
# Context: voice_participant_menu
voice-voice-participant-menu-user-volume = Hlasitost uživatele
# Context: voice_participant
voice-voice-participant-microphone-muted = Mikrofon ztlumen
# Context: voice_participant
voice-voice-participant-muted-by-server = Ztlumeno serverem
# Context: voice_participant
voice-voice-participant-muted-for-you-on-this-device = Ztlumeno pro vás na tomto zařízení
# Context: voice_popup_content
voice-voice-popup-content-install-a-voice-enabled-build-to-use-these-controls = Chcete-li používat tyto ovládací prvky, nainstalujte sestavení s podporou hlasu.
# Context: voice_popup_content
voice-voice-popup-content-microphone = Mikrofon
# Context: voice_popup_content
voice-voice-popup-content-microphone-gain = Zisk mikrofonu
# Context: voice_popup_content
voice-voice-popup-content-microphone-unavailable-a-choose-another-input-you-are-still-connected = Mikrofon není k dispozici. Vyberte jiný vstup. Jste stále připojeni.
# Context: voice_popup_content
voice-voice-popup-content-noise-suppression = Potlačení hluku
# Context: voice_popup_content
voice-voice-popup-content-push-to-talk = Push to talk
# Context: voice_popup_content
voice-voice-popup-content-refresh-devices = Obnovit zařízení
# Context: voice_popup_content
voice-voice-popup-content-reset-levels = Resetovat úrovně
# Context: voice_popup_content
voice-voice-popup-content-speaker-volume = Hlasitost reproduktoru
# Context: voice_popup_content
voice-voice-popup-content-speakers = Reproduktory
# Context: voice_popup_content
voice-voice-popup-content-voice-privacy-code = Hlasový soukromý kód
# Context: voice_processing_controls
voice-voice-processing-controls-adjust-microphone-loudness-automatically = Automaticky nastavte hlasitost mikrofonu.
# Context: voice_processing_controls
voice-voice-processing-controls-applies-to-calls-and-your-local-microphone-test = Platí pro hovory a místní test mikrofonu.
# Context: voice_processing_controls
voice-voice-processing-controls-automatic-gain-control = Automatické ovládání zisku
# Context: voice_processing_controls
voice-voice-processing-controls-echo-cancellation = Zrušení echa
# Context: voice_processing_controls
voice-voice-processing-controls-hold-your-configured-shortcut-when-you-want-to-speak = Když chcete mluvit, podržte nakonfigurovanou zkratku.
# Context: voice_processing_controls
voice-voice-processing-controls-input-profile = Vstupní profil
# Context: voice_processing_controls
voice-voice-processing-controls-input-threshold = Vstupní práh
# Context: voice_processing_controls
voice-voice-processing-controls-mute-and-deafen-always-take-priority = Ztlumení mikrofonu a zvuku má vždy přednost.
# Context: voice_processing_controls
voice-voice-processing-controls-noise-suppression = Potlačení hluku
# Context: voice_processing_controls
voice-voice-processing-controls-off = Vypnuto
# Context: voice_processing_controls
voice-voice-processing-controls-only-transmit-sound-above-this-level-lower-values-pick-up = Přenášejte pouze zvuk nad touto úrovní. Nižší hodnoty zachycují tišší řeč.
# Context: voice_processing_controls
voice-voice-processing-controls-open-microphone-mute-and-push-to-talk-still-apply = Otevřete mikrofon. Stále platí ztlumení a Push to talk.
# Context: voice_processing_controls
voice-voice-processing-controls-push-to-talk = Push to talk
# Context: voice_processing_controls
voice-voice-processing-controls-confirm-before-switching-calls = Potvrdit před přepnutím hovorů
# Context: voice_processing_controls
voice-voice-processing-controls-ask-before-leaving-your-current-call-to-join-another = Zeptat se před opuštěním aktuálního hovoru kvůli připojení k jinému.
# Context: voice_processing_controls
voice-voice-processing-controls-reduce-speaker-audio-picked-up-by-your-microphone = Snižte zvuk reproduktoru zachycovaný vaším mikrofonem.
# Context: voice_processing_controls
voice-voice-processing-controls-removes-keyboard-fan-and-room-noise-from-your-microphone = Odstraňuje hluk z klávesnice, ventilátoru a místnosti z mikrofonu.
# Context: voice_processing_controls
voice-voice-processing-controls-start-the-microphone-test-or-join-a-call-to-see = Spusťte test mikrofonu nebo se připojte k hovoru, abyste viděli svou vstupní úroveň.
# Context: voice_processing_controls
voice-voice-processing-controls-suppression-strength = Síla potlačení
# Context: voice_settings_content
# Context: voice_settings_content
voice-voice-settings-content-camera = Fotoaparát
# Context: voice_settings_content
voice-voice-settings-content-compare-with-the-other-participants-this-code-changes-with-the = Porovnejte s ostatními účastníky. Tento kód se mění se šifrovanou hovorovou skupinou.
# Context: voice_settings_content
voice-voice-settings-content-devices-levels = Zařízení a úrovně
# Context: voice_settings_content
voice-voice-settings-content-install-a-voice-enabled-build-to-use-these-controls = Chcete-li používat tyto ovládací prvky, nainstalujte sestavení s podporou hlasu.
# Context: voice_settings_content
voice-voice-settings-content-voice-privacy-code = Hlasový soukromý kód
# Context: voice_settings_content
voice-voice-settings-content-voice-processing = Zpracování hlasu
# Context: voice_settings_content
voice-voice-settings-content-voice-processing-input-mode = Zpracování hlasu a režim zadávání
# Context: voice_settings
voice-voice-settings-output-settings = Nastavení výstupu
# Context: voice_settings_popup
voice-voice-settings-popup-all-voice-settings = Všechna nastavení hlasu
# Context: voice_settings_popup
voice-voice-settings-popup-input = Vstup
# Context: voice_settings_popup
voice-voice-settings-popup-output = Výstup

## Zkontrolované nepřímé popisky rozhraní
audio-control-cancel = Zrušit
audio-control-pause = Pozastavit
audio-control-replay = Přehrát znovu
audio-control-retry = Zkusit znovu
audio-control-play = Přehrát
archives-action-reload = Načíst znovu
archives-action-retry = Zkusit znovu
archives-action-older = Starší
switcher-kind-voice-roster = Hlasový kanál · účastníci
switcher-kind-direct-message = Soukromá zpráva
switcher-kind-server = Server
switcher-kind-group-direct-message = Skupinová soukromá zpráva
switcher-footer-choose = Vybrat
switcher-footer-open = Otevřít
settings-appearance-sync-with-system = Synchronizovat se systémem
timeline-channel-welcome-title = Vítejte v #{ $channel }
timeline-thread-activity-no-replies = Zatím žádné odpovědi
timeline-thread-activity-one-message = 1 zpráva
timeline-thread-activity-many-messages = { $count } zpráv
timeline-thread-activity-thread = Vlákno
timeline-thread-activity-last-active = { $count } · Naposledy aktivní { $time }
timeline-open-thread = Otevřít vlákno „{ $thread }“
timeline-threads = vlákna
timeline-command-used = použil(a)
timeline-command-a-command = příkaz
timeline-deleted-message-actions-for = Akce odstraněné zprávy od uživatele { $user }
timeline-message-actions-for = Akce zprávy od uživatele { $user }
emoji-picker-popup-gifs = GIFy
emoji-picker-popup-stickers = Nálepky
profile-edit-form-display-name = Zobrazované jméno
profile-edit-form-pronouns = Zájmena
profile-edit-form-about-me = O mně
group-menu-action-saving = Ukládání…
group-menu-action-leaving = Opouštění…
group-menu-action-save = Uložit
forum-tag-filter-selected = Vybráno: { $count }
join-server-customize-users-server = Server uživatele { $user }
search-pane-one-result = { $count } výsledek
search-pane-many-results = Výsledků: { $count }
search-pane-settings = Nastavení vyhledávání
search-pane-sort = Řazení
search-pane-filter-count = Filtry ({ $count })
profiles-remove-friend-title = Odebrat přítele?
profiles-remove-friend-message = Opravdu chcete odebrat uživatele { $user } z přátel?
channel-menu-dialog-category-settings = Nastavení kategorie
channel-menu-dialog-channel-settings = Nastavení kanálu
channel-menu-dialog-settings-subtitle = Upravte nastavení a oprávnění tohoto místa.
channel-menu-discard-title = Zahodit neuložené změny?
channel-menu-discard-message = Neuložené změny tohoto kanálu budou ztraceny.
channel-menu-discard-confirm = Zahodit změny
channel-menu-discard-keep = Pokračovat v úpravách
channel-menu-dialog-duplicate-subtitle = Zkopíruje nastavení a oprávnění. Zprávy se nekopírují.
channel-menu-dialog-create-channel-subtitle = Zvolte typ a název kanálu.
channel-menu-dialog-create-category-subtitle = Kategorie uspořádávají související kanály.
channel-menu-dialog-delete-category-title = Odstranit kategorii?
channel-menu-dialog-delete-category-subtitle = Odstraněním kategorie zůstanou její kanály na serveru.
channel-menu-dialog-delete-channel-subtitle = Odstraněním kanálu se jeho zprávy smažou všem.
channel-menu-dialog-in-category = V kategorii { $category } · dědí oprávnění kategorie
reactions-tooltip-one-other = { $names } a 1 další
reactions-tooltip-many-others = { $names } a dalších { $count }
reactions-tooltip-reacted-by = Na { $emoji } reagovali: { $reactors }
reactions-tooltip-unavailable = Podrobnosti reakcí nejsou dostupné
server-roles-permissions-general-server = Obecná oprávnění serveru
server-roles-permissions-manage-roles = Spravovat role
server-roles-permissions-manage-server = Spravovat server
server-roles-permissions-create-expressions = Vytvářet výrazy
server-roles-permissions-manage-expressions = Spravovat výrazy
server-roles-permissions-manage-nicknames = Spravovat přezdívky
server-roles-permissions-kick-members = Vyhazovat členy
server-roles-permissions-timeout-members = Udělovat členům timeout
server-roles-permissions-administrator = Administrátor
server-roles-permissions-administrator-detail = Uděluje všechna oprávnění a obchází oprávnění kanálů. Udělujte jen lidem, kterým důvěřujete.
pending-status-sending = Odesílání…
pending-status-unknown = Stav doručení neznámý
pending-status-not-sent = Neodesláno
pending-status-sent = Odesláno
profiles-friend-action-remove = Přátelé ✓ · kliknutím odebrat
profiles-friend-action-accept = Přijmout žádost o přátelství
profiles-friend-action-sent = Žádost o přátelství odeslána
profiles-friend-action-loading = Načítání stavu přátelství…
server-admin-members-signals = Signály
server-integrations-count-one-webhook = { $count } webhook
server-integrations-count-many-webhooks = Webhooky: { $count }
server-integrations-count-one-channel = { $count } kanál
server-integrations-count-many-channels = Kanály: { $count }
server-integrations-count-one-linked-webhook = { $count } propojený webhook
server-integrations-count-many-linked-webhooks = Propojené webhooky: { $count }
server-invites-revoke-title = Zrušit pozvánku?
server-invites-revoke-message = Pomocí discord.gg/{ $code } se už k tomuto serveru nepůjde připojit.
server-notifications-title = Nastavení oznámení
server-notifications-default = Použít výchozí nastavení serveru
server-notifications-default-all = Aktuálně: všechny zprávy
server-notifications-default-mentions = Aktuálně: pouze zmínky
server-notifications-default-unknown = Výchozí nastavení serveru není dostupné
server-notifications-all = Všechny zprávy
server-notifications-mentions = Pouze zmínky
server-notifications-nothing = Nic
server-notifications-muted = Ztlumeno
server-notifications-mute = Ztlumit server
server-notifications-everyone = Potlačit @everyone a @here
server-notifications-roles = Potlačit zmínky rolí
server-notifications-overrides = Výjimky oznámení pro kanály stále platí. Ztlumení zůstane zapnuté, dokud ho nevypnete.
server-notifications-unknown = Některá nastavení nejsou dostupná. Uložením se změní pouze možnosti, které vyberete.
server-notifications-offline = Pro změnu nastavení oznámení se znovu připojte.
server-notifications-save = Uložit změny
server-notifications-saving = Ukládání…

search-page-label = Stránka
search-page-previous = Předchozí stránka
search-page-next = Další stránka
search-page-go = Přejít na stránku
search-page-retry = Zkusit stránku znovu
search-header-input-search-in = Hledat v { $name }
search-open-filters-in-a-specific-channel = V konkrétním kanálu
search-open-filters-in-channel = v: kanál
search-overlays-in-channel = V kanálu
search-overlays-no-matching-channels = Žádné odpovídající kanály.
search-filters-channel-picker-choose-a-channel = Vyberte kanál
search-filters-channel-picker-search-channels = Hledat kanály
search-page-previous-short = Předchozí
search-page-next-short = Další
search-result-today-at = Dnes v { $time }
search-result-yesterday-at = Včera v { $time }
timeline-unread-banner-new-since =
    { $count ->
        [one] { $count } nová zpráva od { $time }
        [few] { $count } nové zprávy od { $time }
       *[other] { $count } nových zpráv od { $time }
    }
timeline-unread-banner-new-since-more =
    { $count ->
        [one] { $count }+ nová zpráva od { $time }
        [few] { $count }+ nové zprávy od { $time }
       *[other] { $count }+ nových zpráv od { $time }
    }

## crates/ui/src/onboarding.rs
# Context: show
onboarding-show-try-again = Zkusit znovu
# Context: show
onboarding-show-close = Zavřít
# Context: show
onboarding-show-please-wait = Počkej prosím…
# Context: show
onboarding-show-finish = Dokončit
# Context: show
onboarding-show-not-now = Teď ne
# Context: body
onboarding-body-submitted = Žádost odeslána. Moderátor ji posoudí; psát budeš moct po schválení.
# Context: body
onboarding-body-rejected = Tento server žádost zamítl.
# Context: body
onboarding-body-loading = Načítání uvítání serveru…
# Context: body
onboarding-body-all-set = Vše hotovo. Tady už nic nezbývá doplnit.
# Context: rules
onboarding-rules-heading = Pravidla serveru
# Context: rules
onboarding-rules-review = Než budeš moct psát, moderátor tyto odpovědi zkontroluje.
# Context: field
onboarding-field-unsupported = Tento server klade otázku, kterou Serein zatím neumí zobrazit. Dokonči připojení v aplikaci Discord.

## crates/ui/src/lib.rs
# Context: composer
lib-composer-onboarding-rules-pending = Přijmi pravidla tohoto serveru, abys mohl(a) začít psát.
# Context: composer
lib-composer-onboarding-incomplete = Dokonči připojení k serveru a odemkni další kanály.
# Context: composer
lib-composer-onboarding-complete = Dokončit uvítání
# Context: composer
lib-composer-no-permission = Nemáš oprávnění posílat zprávy v tomto kanálu.
# Context: composer
lib-composer-timed-out = Máš časový limit a do jeho konce nemůžeš na tomto serveru posílat zprávy.
# Context: composer
lib-composer-verify-phone = Než budeš moct na tomto serveru posílat zprávy, musíš mít u účtu Discord ověřený telefon.
# Context: composer
lib-composer-verify-email = Než budeš moct na tomto serveru posílat zprávy, musíš ověřit svůj e-mail.
# Context: composer
lib-composer-account-age = Aby šlo na tomto serveru posílat zprávy, musí být tvůj účet na Discordu registrovaný alespoň { $minutes } minut.
# Context: composer
lib-composer-member-age = Aby šlo na tomto serveru posílat zprávy, musíš být členem alespoň { $minutes } minut.
profiles-message-placeholder = Zpráva pro @{ $user }
profiles-message-send = Odeslat zprávu
profiles-message-open-chat = Otevřít chat
profiles-message-sending = Otevírání soukromé zprávy…
user-menu-contents-start-a-call = Zahájit hovor
verification-show-complete-the-check-to-open-this-conversation = Dokonči ověření a otevři tuto konverzaci.
verification-show-discord-requires-a-security-check-before-you-can-message = Discord vyžaduje bezpečnostní ověření, než této osobě budeš moct napsat.
verification-show-complete-the-check-to-send-this-message = Dokonči ověření a odešli tuto zprávu.
verification-show-discord-requires-a-security-check-before-this-message = Discord vyžaduje bezpečnostní ověření, než bude možné tuto zprávu odeslat.
profiles-message-busy = Čeká se na dokončení jiné akce…
profiles-message-offline = Pro odeslání zprávy se znovu připoj

voice-recipient-ring = Znovu zavolat
voice-recipient-stop-ringing = Zastavit vyzvánění
voice-recipient-ringing = Vyzvání…
voice-recipient-not-in-call = Není v hovoru
reconnect-now = Znovu připojit

# Explicit public attachment hosting
public-upload-host-file = Sdílet odkazem…
public-upload-heading = Sdílet veřejným odkazem
public-upload-subtitle = Nahrajte soubor na veřejné úložiště a pošlete jeho odkaz místo přílohy Discordu
public-upload-offline = Offline náhled · žádný soubor se nenahrává
public-upload-host = Úložiště souborů
public-upload-host-x0at = Až 1 GB · uchováno 3 až 100 dní, menší soubory déle
public-upload-host-catbox = Až 200 MB (GIF 20 MB) · může být odstraněn po dvou letech bez přístupu
public-upload-host-litterbox = Až 1 GB · dočasné, smazáno po 72 hodinách
public-upload-over-limit = { $size } · nad vaším limitem nahrávání na Discord ({ $limit })
public-upload-over-limit-server = { $size } · nad limitem nahrávání tohoto serveru ({ $limit })
public-upload-uploading = Nahrávání na { $host } · { $sent } z { $total }
public-upload-privacy = Kdokoli s odkazem může soubor otevřít. Nahraje se beze změny včetně metadat mimo Discord a Serein jej později nemůže smazat.
public-upload-review = Zatím se nic neodesílá. Přidejte odkaz do konceptu nebo jej zkopírujte a pak jej sami odešlete.
public-upload-return = Pro přidání odkazu se vraťte do původní konverzace.
public-upload-preparing = Příprava veřejného nahrávání…
public-upload-limits = Soubor je příliš velký nebo tohoto typu, který úložiště nepřijímá
public-upload-add = Přidat do konceptu
public-upload-copy = Kopírovat odkaz
public-upload-close = Zavřít
public-upload-cancel-upload = Zrušit nahrávání
public-upload-upload = Nahrát na { $host }
public-upload-cancel = Zrušit
public-upload-draft-full = Koncept je plný; před zavřením zkopírujte veřejný odkaz
public-upload-leave = Odchod zruší veřejné nahrávání a zahodí odkaz v dialogu. Již nahrané soubory mohou zůstat na úložišti; před pokračováním zkopírujte odkaz.
public-upload-error-cancelled = Veřejné nahrávání zrušeno; přijatá data mohou zůstat na úložišti
public-upload-error-prepare = Veřejné nahrávání se nepodařilo připravit
public-upload-error-changed = Soubor se změnil nebo je nedostupný; vyberte jej znovu
public-upload-error-failed = Veřejné nahrávání selhalo; přijatá data mohou zůstat na úložišti
public-upload-error-rejected = Úložiště odmítlo nahrávání; žádná zpráva Discordu nebyla odeslána
public-upload-error-incomplete = Veřejné nahrávání je neúplné; přijatá data mohou zůstat na úložišti
public-upload-error-response-limit = Odpověď úložiště souborů překročila limit
public-upload-error-interrupted = Veřejné nahrávání přerušeno; přijatá data mohou zůstat na úložišti
public-upload-error-invalid-link = Úložiště souborů vrátilo neplatný odkaz
public-upload-error-busy = Počkejte na dokončení aktuální operace s přílohou
public-upload-retry = Zkusit znovu
public-upload-error-unavailable = Toto úložiště je nedostupné nebo nyní nepřijímá nahrávání. Zkuste to znovu s jiným úložištěm.
public-upload-oversized = Soubory nad { $limit } nelze s vaším plánem odeslat. Odeberte je, nebo místo toho sdílejte odkaz.
public-upload-oversized-server = Úroveň boostů tohoto serveru umožňuje soubory do { $limit }. Větší soubory odeberte, nebo místo nich sdílejte odkaz.
public-upload-error-conversation = Před veřejným nahráním se vraťte do původní konverzace a znovu zkontrolujte soubor
public-upload-error-selection = Výběr se změnil; před veřejným nahráním znovu zkontrolujte soubor
public-upload-error-missing = Před veřejným nahráním znovu vyberte soubor

message-preview-limit = Tato zpráva překračuje limit nativního rozvržení textu.
voice-call-moved-to-another-client = Relace hovoru na tomto zařízení byla nahrazena

# Synchronizované oblíbené GIFy (neoficiální nastavení účtu).
gif-favorites-sync-refresh = Obnovit z Discordu
gif-favorites-sync-failed = Synchronizace selhala; místní oblíbené zůstávají. Před další změnou obnovte seznam.
gif-favorites-sync-unsupported = Oblíbené na Discordu nejsou podporované nebo překračují bezpečný limit.
gif-favorites-sync-unconfirmed = Změna nebyla potvrzena. Před opakováním obnovte seznam.

server-settings-page-safety = Bezpečnost

server-settings-nav-title = Nastavení serveru

server-settings-safety-subtitle = Určete, kdo může na tomto serveru psát a která média Discord kontroluje kvůli explicitnímu obsahu.

server-settings-safety-community-note = Komunitní servery vyžadují alespoň nízkou úroveň ověření a kontrolu médií od všech členů.

server-settings-safety-verification = Úroveň ověření

server-settings-safety-verification-help = Členové musí splnit tato kritéria, než budou moci psát do textových kanálů nebo zahájit přímou zprávu.

server-settings-safety-verification-none = Žádná

server-settings-safety-verification-none-detail = Bez omezení

server-settings-safety-verification-low = Nízká

server-settings-safety-verification-low-detail = Musí mít na účtu Discord ověřený e-mail.

server-settings-safety-verification-medium = Střední

server-settings-safety-verification-medium-detail = Musí být také registrováni na Discordu déle než 5 minut.

server-settings-safety-verification-high = Vysoká

server-settings-safety-verification-high-detail = Musí být také členy tohoto serveru déle než 10 minut.

server-settings-safety-verification-highest = Nejvyšší

server-settings-safety-verification-highest-detail = Musí mít na účtu Discord ověřený telefon.

server-settings-safety-filter = Filtr explicitního obsahu médií

server-settings-safety-filter-help = Automaticky rozpoznávat a blokovat média na tomto serveru, která mohou obsahovat explicitní obsah.

server-settings-safety-filter-disabled = Nekontrolovat žádná média

server-settings-safety-filter-no-roles = Kontrolovat média od členů bez role

server-settings-safety-filter-all = Kontrolovat média od všech členů

server-settings-profile-form-banner-custom = Vlastní barva

server-settings-profile-form-banner-custom-help = Vyberte předvolbu výše nebo libovolnou barvu banneru.

server-settings-profile-server-id = ID serveru

server-settings-profile-server-id-help = Toto ID použijte s boty, moderačními nástroji a žádostmi o podporu.

server-settings-profile-copy-id = Kopírovat ID

server-settings-engagement-system-welcome = Poslat náhodnou uvítací zprávu, když se někdo připojí k serveru.

server-settings-engagement-system-welcome-sticker = Vyzvat členy, aby na uvítací zprávy odpověděli nálepkou.

server-settings-engagement-system-boost = Poslat zprávu, když někdo boostne tento server.

server-settings-engagement-system-tips = Posílat užitečné tipy k nastavení serveru.

server-invites-header-subtitle = Sdílejte odkazy, přes které se lidé mohou připojit k tomuto serveru.

server-audit-log-header-subtitle = Záznam moderačních zásahů a změn nastavení na tomto serveru.

server-audit-log-empty-detail = Zkuste jiného uživatele nebo akci, nebo obnovte a zkontrolujte nové události.


server-members-show-in-channel-list = Zobrazit členy v seznamu kanálů

server-emoji-section-static = Statické emoji

server-emoji-empty-static = Zatím žádné emoji

server-emoji-empty-animated = Zatím žádné animované emoji

server-emoji-empty-detail = Nahrajte obrázek a přidejte ho. Z GIFů se stanou animované emoji.

server-stickers-empty-detail = Nahrajte obrázek a přidejte svou první nálepku.

screen-macos-system-picker = Vybrat systémovým dialogem macOS

screen-macos-system-picker-kind = Systémový výběr obsahu

member-in-voice = V hlasovém chatu
settings-chat-box = Psaní zpráv
settings-convert-emoticons = Automaticky převádět emotikony ve zprávách na emoji
settings-convert-emoticons-description = Při odesílání nebo úpravě zpráv převést samostatné emotikony jako :) na 🙂. Kód a odkazy zůstanou beze změny.
settings-send-timestamps = Převádět časy při odesílání na časová razítka
settings-send-timestamps-description = Samotný čas, například 14:30 nebo 2:30pm, se změní na časové razítko Discordu pro jeho další výskyt ve vašem místním čase. Časy v kódu, odkazech a existujících razítkách zůstanou beze změny.
composer-replacements-too-large = Nahrazení by zprávu příliš zvětšila, proto nebyla použita.
composer-rewrite-too-long = Přepsaný text přesahuje limit { $limit } znaků, takže původní text zůstal beze změny.
composer-replacements-removed-all-text = Nahrazení odstranila veškerý text zprávy, takže původní text zůstal beze změny.
settings-text-replace-budget = Nahrazení jsou omezena na celkem 2048 bajtů; poslední změna nebyla zachována.
settings-text-replace-control-chars = Pravidla nesmí obsahovat řídicí znaky, například tabulátor; poslední změna nebyla zachována.
settings-unindent-code-blocks = Při odesílání odstranit společné odsazení z bloků kódu
settings-unindent-code-blocks-description = Ohraničené bloky kódu ztratí odsazení, které sdílejí všechny neprázdné řádky, takže vložený kód začne na levém okraji. Relativní odsazení uvnitř bloku se zachová.
settings-text-replace = Nahrazování textu
settings-text-replace-description = Pravidla se spouštějí v pořadí na odchozích zprávách mimo kód. Shoda je doslovný text, nikdy vzor. Nejvýše 32 pravidel.
settings-text-replace-on-edits = Použít nahrazení i při úpravách
settings-text-replace-on-edits-description = Spouštět tato pravidla i na upravených zprávách, nejen na nových.
settings-text-replace-empty = Zatím žádná nahrazení. Přidejte jedno pro přepsání odchozího textu při odeslání.
settings-text-replace-find = Najít
settings-text-replace-with = Nahradit
settings-text-replace-whole-word = Celé slovo
settings-text-replace-move-up = Posunout pravidlo nahoru
settings-text-replace-move-down = Posunout pravidlo dolů
settings-text-replace-delete = Odstranit pravidlo
settings-text-replace-add = Přidat nahrazení
settings-motion = Pohyb
settings-reduce-motion = Omezit pohyb
settings-reduce-motion-description = Nabídky, dialogy a panely se zobrazí hned, bez zvětšování, posouvání a prolínání.
settings-reduce-motion-on = Zapnuto
settings-reduce-motion-off = Vypnuto
settings-username-display = Uživatelské jméno v záhlavích
settings-username-display-description = Zobrazovat uživatelské jméno účtu vedle zobrazovaného jména, nebo místo něj, v záhlavích zpráv.
settings-username-off = Vypnuto
settings-username-beside = Vedle jména
settings-username-replace = Místo jména
settings-show-device-indicator = Zobrazovat ikony zařízení
settings-show-device-indicator-description = Zobrazovat ikony počítače, mobilu, webu nebo VR vedle jmen v seznamech členů, přímých zprávách a záhlavích, podle již přijaté přítomnosti.
platform-desktop = Počítač
platform-mobile = Mobil
platform-web = Web
platform-vr = Náhlavní sada VR
settings-preload-on-hover = Předem načítat po najetí myší
settings-preload-on-hover-description = Načíst konverzaci, profil nebo výběr GIFů, když na nich spočine ukazatel, aby se otevřely okamžitě. Používá stejné požadavky jako otevření, nejvýše 12 za minutu pro každý druh.
settings-auto-idle = Při nepřítomnosti přepnout na Nečinný
settings-auto-idle-description = Po níže nastavené době bez vstupu z klávesnice nebo myši, případně ihned po zamčení počítače, se zobrazíte jako Nečinný. Neplatí během hlasových hovorů.
settings-idle-after = Doba do nečinnosti
settings-idle-after-minutes =
    { $count ->
        [one] { $count } minuta
        [few] { $count } minuty
       *[other] { $count } minut
    }

profiles-board = Board
profiles-board-unavailable = This profile’s board is unavailable.
profiles-board-empty = No games on this board yet.
profiles-board-show-more = Show more
profiles-board-show-less = Show less
profiles-activity-empty = Žádná sdílená aktivita.
profiles-in-voice-server = na serveru { $server }
profiles-in-voice-join = Připojit se
profiles-in-voice-joined = V tomto hlasovém kanálu už jste.
profiles-in-voice-failed = Nejprve zavřete neúspěšný hovor a pak se připojte znovu.
profiles-in-voice-unavailable = K tomuto hlasovému kanálu se teď nemůžete připojit.
profiles-mutuals-empty = Nothing to show here.

reading-double-click-reaction = Double-click reaction

## crates/platform/src/app_menu.rs
# Context: macos_menu_bar
app-menu-about = O aplikaci Serein
# Context: macos_menu_bar
app-menu-updates = Vyhledat aktualizace…
# Context: macos_menu_bar
app-menu-settings = Nastavení…
# Context: macos_menu_bar
app-menu-services = Služby
# Context: macos_menu_bar
app-menu-hide = Skrýt Serein
# Context: macos_menu_bar
app-menu-hide-others = Skrýt ostatní
# Context: macos_menu_bar
app-menu-show-all = Zobrazit vše
# Context: macos_menu_bar
app-menu-quit = Ukončit Serein
# Context: macos_menu_bar
app-menu-file = Soubor
# Context: macos_menu_bar
app-menu-close-window = Zavřít okno
# Context: macos_menu_bar
app-menu-edit = Úpravy
# Context: macos_menu_bar
app-menu-undo = Odvolat
# Context: macos_menu_bar
app-menu-redo = Zopakovat
# Context: macos_menu_bar
app-menu-cut = Vyjmout
# Context: macos_menu_bar
app-menu-copy = Kopírovat
# Context: macos_menu_bar
app-menu-paste = Vložit
# Context: macos_menu_bar
app-menu-select-all = Vybrat vše
# Context: macos_menu_bar
app-menu-emoji = Emoji a symboly
# Context: macos_menu_bar
app-menu-view = Zobrazení
# Context: macos_menu_bar
app-menu-actual-size = Skutečná velikost
# Context: macos_menu_bar
app-menu-zoom-in = Zvětšit
# Context: macos_menu_bar
app-menu-zoom-out = Zmenšit
# Context: macos_menu_bar
app-menu-full-screen = Přejít na celou obrazovku
# Context: macos_menu_bar
app-menu-window = Okno
# Context: macos_menu_bar
app-menu-minimize = Minimalizovat
# Context: macos_menu_bar
app-menu-zoom = Zvětšit/zmenšit
# Context: macos_menu_bar
app-menu-bring-all-to-front = Převést vše do popředí
# Context: macos_menu_bar
app-menu-help = Nápověda
# Context: macos_menu_bar
app-menu-github = Serein na GitHubu
# Context: macos_menu_bar
app-menu-report-issue = Nahlásit problém…

## crates/model/src/system_messages.rs
# Context: system_message
system-message-a-member = člen
# Context: system_message
system-message-added = { $actor } přidal(a) uživatele { $target } do konverzace.
# Context: system_message
system-message-left = { $actor } opustil(a) konverzaci.
# Context: system_message
system-message-removed = { $actor } odebral(a) uživatele { $target } z konverzace.
# Context: system_message
system-message-call = { $actor } zahájil(a) hovor.
# Context: system_message
system-message-channel-name = { $actor } změnil(a) název kanálu.
# Context: system_message
system-message-channel-name-value = { $actor } změnil(a) název kanálu: { $value }
# Context: system_message
system-message-channel-icon = { $actor } změnil(a) ikonu kanálu.
# Context: system_message
system-message-pinned = { $actor } připnul(a) zprávu do tohoto kanálu.
# Context: system_message
system-message-joined = Vítejte, { $actor }! Připojil(a) se k serveru.
# Context: system_message
system-message-boosted = { $actor } boostnul(a) server!
# Context: system_message
system-message-boosted-level = { $actor } boostnul(a) server! Server dosáhl úrovně { $level }.
# Context: system_message
system-message-channel-follow = { $actor } přidal(a) sledování kanálu.
# Context: system_message
system-message-discovery-disqualified = Tento server už nesplňuje podmínky pro Objevování serverů.
# Context: system_message
system-message-discovery-requalified = Tento server opět splňuje podmínky pro Objevování serverů.
# Context: system_message
system-message-discovery-warning = Upozornění na podmínky pro Objevování serverů.
# Context: system_message
system-message-discovery-final-warning = Poslední upozornění na podmínky pro Objevování serverů.
# Context: system_message
system-message-thread = { $actor } založil(a) vlákno.
# Context: system_message
system-message-thread-value = { $actor } založil(a) vlákno: { $value }
# Context: system_message
system-message-thread-starter = Vlákno založené z dřívější zprávy.
# Context: system_message
system-message-invite-reminder = Připomínka pozvánky · Pozvěte lidi na tento server.
# Context: system_message
system-message-automod = Akce AutoModu.
# Context: system_message
system-message-role-subscription = { $actor } zakoupil(a) nebo obnovil(a) předplatné role.
# Context: system_message
system-message-premium-upsell = Nabídka prémiového předplatného.
# Context: system_message
system-message-stage-start = { $actor } zahájil(a) Pódium.
# Context: system_message
system-message-stage-end = Pódium skončilo.
# Context: system_message
system-message-stage-speaker = { $actor } teď mluví na Pódiu.
# Context: system_message
system-message-stage-raise-hand = { $actor } žádá o slovo.
# Context: system_message
system-message-stage-topic = { $actor } změnil(a) téma Pódia.
# Context: system_message
system-message-application-subscription = Prémiové předplatné aplikace serveru.
# Context: system_message
system-message-raid-alert-enabled = Režim výstrahy serveru je zapnutý.
# Context: system_message
system-message-raid-alert-disabled = Režim výstrahy serveru je vypnutý.
# Context: system_message
system-message-raid-report = Byl nahlášen nájezd na server.
# Context: system_message
system-message-false-alarm = Incident na serveru byl nahlášen jako planý poplach.
# Context: system_message
system-message-purchase = Oznámení o nákupu.
# Context: system_message
system-message-poll-closed = Anketa { $question } od uživatele { $actor } skončila.
# Context: system_message
system-message-poll-result = Výsledky ankety.
# Context: system_message
system-message-stream-hd = { $actor } přepnul(a) stream do HD.
# Context: system_message
system-message-report-deleted = { $actor } smazal(a) nahlášenou zprávu.
# Context: system_message
system-message-timed-out = { $actor } dal(a) uživateli { $target } timeout.
# Context: system_message
system-message-kicked = { $actor } vyhodil(a) uživatele { $target }.
# Context: system_message
system-message-banned = { $actor } zabanoval(a) uživatele { $target }.
# Context: system_message
system-message-report-resolved = { $actor } vyřešil(a) nahlášení.
# Context: system_message
system-message-voice-hangout = { $actor } zahájil(a) hlasové setkání.
# Context: system_message
system-message-friend-accepted = { $actor } přijal(a) vaši žádost o přátelství.

## crates/ui/src/lib.rs composer
# Context: composer_placeholder
composer-placeholder = Zpráva
# Context: composer_placeholder
composer-placeholder-channel = Zpráva do #{ $channel }
# Context: composer_placeholder
composer-placeholder-direct = Zpráva pro @{ $name }

# Context: timeline_dm_intro
timeline-dm-intro = Toto je začátek vaší historie přímých zpráv s uživatelem { $name }.
# Context: timeline_group_intro
timeline-group-intro = Vítejte na začátku skupiny { $name }.

# Context: timeline_channel_intro
timeline-channel-intro-title = Vítejte v #{ $channel }!
# Context: timeline_channel_intro
timeline-channel-intro-start = Toto je začátek kanálu #{ $channel }.
show-user-profile = Zobrazit profil uživatele
hide-user-profile = Skrýt profil uživatele
view-full-profile = Zobrazit celý profil
# Context: text_menu
text-menu-cut = Vyjmout
text-menu-copy = Kopírovat
text-menu-paste = Vložit
text-menu-select-all = Vybrat vše
# Context: text_menu
spelling-no-suggestions = Žádné návrhy
# Context: text_menu
spelling-add-to-dictionary = Přidat do slovníku
# Context: text_menu
spelling-check-spelling = Kontrola pravopisu
# Context: text_menu
spelling-languages = Jazyky
spelling-unavailable = Nedostupné (pro nový pokus zrušte a znovu zaškrtněte)
# Context: media_box
forum-composer-attached-files = Přiložené soubory: { $count }
forum-composer-remove-file = Odebrat { $file }
post-menu-post-action-failed = Akce s příspěvkem selhala
post-menu-thread-action-failed = Akce s vláknem selhala

# Context: badges
badges-nitro = Nitro
# Context: badges
badges-rarity-common = Běžný
# Context: badges
badges-rarity-rare = Vzácný
# Context: badges
badges-rarity-epic = Epický
# Context: badges
badges-rarity-mythic = Mýtický
# Context: badges
badges-always-visible = Na profilu se zobrazuje vždy
# Context: badges
badges-click-show = Kliknutím zobrazíte
# Context: badges
badges-click-hide = Kliknutím skryjete
# Context: badges
badges-customize-title = Přizpůsobit odznaky
# Context: badges
badges-customize-hint = Přetažením změníte pořadí a skryjete ty, které ostatní nemají vidět.
# Context: badges
badges-none = Zatím žádné odznaky k zobrazení.
# Context: badges
badges-reset = Obnovit
# Context: badges
badges-saving = Ukládání…
# Context: badges
badges-save = Uložit
# Context: badges
badges-view = Zobrazit odznaky
# Context: badges
badges-your = Vaše odznaky
# Context: badges
badges-user = Odznaky uživatele { $name }
# Context: badges
badges-browse = Procházejte své odznaky a objevte nové, které můžete získat.
# Context: badges
badges-available = K odemčení
# Context: badges
badges-customize-button = Přizpůsobit odznaky
# Context: badges
badges-close = Zavřít
# Context: badges
badges-locked = Zatím neodemčeno
# Context: badges
badges-date-unlocked = Datum odemčení
# Context: badges
badges-rarity = Vzácnost
# Context: badges
badges-max-level = Dosáhli jste nejvyšší úrovně tohoto odznaku.
# Context: badges
badges-next-level = Další úroveň: { $tier }
# Context: badges
badges-all-levels = Zobrazit všechny úrovně
# Context: badges
badges-hide-levels = Skrýt úrovně
# Context: badges
badges-manage = Spravovat odznaky
page-language-time = Jazyk a čas
description-language-time = Jazyk rozhraní a zobrazení času.
page-quick = Rychlé nastavení
description-quick = Nejčastěji měněná nastavení na jednom místě.
page-accessibility = Přístupnost
description-accessibility = Velikost textu, hustota, přiblížení a pohyb.
settings-search-accessibility-keywords = písmo font posouvání rolování animace rozestupy mezery
section-experience = Prostředí
settings-related = Související nastavení
settings-preview-first = Takhle budou vypadat vaše zprávy.
settings-preview-second = Druhý řádek ukazuje rozestupy.
settings-preview-third = A tady je odkaz:
settings-accessibility-density = Hustota zobrazení
settings-accessibility-reset = Obnovit přístupnost
settings-more-sounds = Zobrazit další zvuky ({$count})
settings-more-sounds-description = Ztlumení, vypnutí zvuku, hovory, kamera a sdílení obrazovky
settings-cosmetics-choose = Vybrat, co zobrazovat
settings-cosmetics-choose-description = Dekorace, jmenovky, efekty, styly jmen a značky serverů
settings-voice-advanced = Pokročilá nastavení hlasu
settings-voice-advanced-description = Kvalita mikrofonu a přepínání mezi hovory
time-format-group = Formát času
time-format-auto = Automaticky
time-format-12-hour = 12hodinový
time-format-24-hour = 24hodinový
profiles-status-edit = Upravit stav
profiles-status-clear = Vymazat stav
send-throttled-title = Hola hola, moc pálivé
send-throttled-body = Posíláte zprávy příliš rychle!
send-throttled-dismiss = Vstoupit do zóny klidu
slowmode-enabled = Pomalý režim je zapnutý
profiles-private-profile = Soukromý profil
profiles-private-notice = Profil uživatele { $name } je soukromý, takže některé informace jsou skryté. Pošlete žádost o přátelství, abyste viděli víc.
settings-cosmetics-name-styles = Styly jmen
settings-cosmetics-name-styles-description = Písma, barvy a efekty zobrazovaných jmen s Nitrem.
settings-cosmetics-all = Zobrazit veškerou kosmetiku
settings-cosmetics-all-description = Vše níže najednou. Vypnutím se také přechodová jména vykreslí jednou barvou.
settings-cosmetics-gradient-names = Přechodová jména
settings-cosmetics-gradient-names-description = Jména rolí a Nitro, která prolínají několik barev. Po vypnutí se vykreslí svou první barvou.
settings-cosmetics-clan-tags = Značky serverů
settings-cosmetics-clan-tags-description = Značka serveru, kterou má člověk u svého jména v profilech, seznamech členů a zprávách.
search-overlays-message-contains = Zpráva obsahuje
search-overlays-no-matching-content-types = Žádné odpovídající typy obsahu
search-overlays-history = Historie
search-overlays-clear-history = Vymazat historii hledání
game-mentions-loading = Načítání her…
game-mentions-header = HRY ODPOVÍDAJÍCÍ @{ $query }
game-mentions-unavailable = Hry nejsou dostupné.
game-mentions-empty = Žádné odpovídající hry.
game-mentions-retry = Zkusit znovu
main-sign-in-rate-limited-detail = Discord omezuje toto přihlášení. Než to zkusíte znovu, počkejte. Dřívější pokus může čekání prodloužit.
typing-badge-typing = Píše…

# New message
new-message-title = Nová zpráva
new-message-subtitle = Skupinové DM mohou mít až 10 členů.
new-message-search = Hledat
new-message-hint = Přidejte přátele a začněte přímou zprávu nebo skupinu.
new-message-no-people-found = Nikdo neodpovídá hledání.
new-message-create = Vytvořit zprávu
new-message-cancel = Zrušit
setup-appearance-title = Přizpůsobte si ho
setup-appearance-body = Režim a barvy se projeví hned při výběru
setup-window-title = Průhledné okno
setup-window-body = Nechte plochu prosvítat za panely Serein
setup-window-transparency-description = Motivy mohou efekt doladit, dokud je zapnutý.
setup-window-restart = Zapnutí nebo vypnutí průhlednosti vyžaduje restart Serein. Vaše volba je už uložena.
setup-desktop-title = Na vaší ploše
setup-desktop-body = Zda se Serein spouští s počítačem, jeho záhlaví okna a oznamovací oblast
setup-profiles-title = Kosmetika profilu
setup-profiles-body = Co toto zařízení vykresluje kolem lidí a jejich jmen
setup-chat-title = Jak se chat čte
setup-chat-body = Velikost textu, rozestupy zpráv a čas u každé zprávy
setup-notifications-title = Co se k vám dostane
setup-notifications-body = Co Serein udělá, když přijde zpráva, zatímco jste jinde
setup-notifications-desktop-description = Bannery pro přímé zprávy a zmínky. Servery a kanály doladíte v jejich nabídkách.
setup-notifications-sounds = Zvuky oznámení
setup-notifications-sounds-description = Zvuky zpráv, hovorů a hlasu. Jednotlivé zvuky vyberete v Nastavení.
setup-voice-title = Váš mikrofon
setup-voice-body = Jak zníte v hovorech. Zařízení a úrovně najdete v Nastavení.
setup-voice-noise-description = Odfiltruje klávesnici, ventilátory a hluk místnosti dřív, než opustí váš mikrofon.
setup-later-in-settings = Vše najdete i později v Nastavení
setup-back = Zpět
setup-skip = Přeskočit
setup-continue = Pokračovat
setup-done = Hotovo
setup-run-again = Znovu spustit úvodní nastavení
setup-run-again-description = Projděte znovu vzhled, okno, plochu, kosmetiku, chat, oznámení a hlas.
setup-run-again-action = Spustit

## Zkratky pro oznámení a časové značky v editoru zpráv
mention-shortcut-silent = @silent — odeslat bez push oznámení
mention-shortcut-time = @time — vybrat časovou značku
message-silent-indicator = Tichá zpráva
message-silent-hint = Push oznámení a oznámení na ploše jsou potlačena. Odznaky zmínek zůstávají.
timestamp-picker-title = Vložit časovou značku
timestamp-picker-date = Datum (RRRR-MM-DD)
timestamp-picker-clock = Čas (HH:MM:SS)
timestamp-picker-offset = Posun vůči UTC (±HH:MM)
timestamp-picker-offset-hint = Výchozí hodnota je váš aktuální místní posun. Upravte ji pro jiné časové pásmo nebo změnu letního času.
timestamp-picker-format = Formát zobrazení
timestamp-picker-invalid = Zadejte platné datum, čas a posun vůči UTC.
timestamp-picker-rejected = Koncept se změnil nebo se časová značka nevejde. Zrušte dialog a zkuste to znovu.
timestamp-picker-cancel = Zrušit
timestamp-picker-insert = Vložit
timestamp-style-default = Výchozí datum a čas
timestamp-style-t = Krátký čas
timestamp-style-long-time = Čas se sekundami
timestamp-style-d = Krátké datum
timestamp-style-long-date = Dlouhé datum
timestamp-style-f = Datum a čas
timestamp-style-full = Úplné datum a čas
timestamp-style-relative = Relativní čas
timestamp-style-short-date-time = Krátké datum a čas
timestamp-style-short-date-seconds = Krátké datum a čas se sekundami
# Context: moderation
moderation-menu-timeout = Oddechový čas pro { $name }
# Context: moderation
moderation-menu-kick = Vyhodit { $name }
# Context: moderation
moderation-menu-ban = Zabanovat { $name }
# Context: moderation
moderation-timeout-detail = Do konce oddechového času nemůže psát zprávy, reagovat ani se připojovat k hlasovým kanálům.
# Context: moderation
moderation-kick-detail = Může se znovu připojit pomocí nové pozvánky.
# Context: moderation
moderation-ban-detail = Nemůže se znovu připojit, dokud ban nezrušíte.
# Context: moderation
moderation-duration-60-seconds = 60 sekund
# Context: moderation
moderation-remove-timeout = Zrušit oddechový čas
# Context: moderation
moderation-delete-history = Smazat historii zpráv
# Context: moderation
moderation-delete-none = Nic nemazat
# Context: moderation
moderation-delete-hour = Poslední hodina
# Context: moderation
moderation-delete-day = Posledních 24 hodin
# Context: moderation
moderation-delete-week = Posledních 7 dní
# Context: moderation
moderation-confirm-timeout = Oddechový čas
# Context: moderation
moderation-confirm-ban = Zabanovat
native-login-email-or-phone = E-mail nebo telefonní číslo
native-login-password = Heslo
native-login-forgot-password = Zapomněli jste heslo?
native-login-log-in = Přihlásit se
native-login-logging-in = Přihlašování…
native-login-need-an-account = Potřebujete účet?
native-login-register = Zaregistrovat se
native-login-or = nebo
native-login-back-to-saved-accounts = Zpět na uložené účty
native-login-credentials-note = Vaše heslo a kódy jdou přímo do Discordu a nikdy se neukládají.
native-login-mfa-title = Dvoufázové ověření
native-login-mfa-totp-subtitle = Zadejte 6místný kód z ověřovací aplikace
native-login-mfa-sms-subtitle = Zadejte kód, který vám Discord poslal SMS zprávou
native-login-mfa-backup-subtitle = Zadejte jeden ze svých záložních kódů
native-login-mfa-totp-label = Ověřovací kód
native-login-mfa-sms-label = Kód z SMS
native-login-mfa-backup-label = Záložní kód
native-login-mfa-six-digits = 6místný kód
native-login-mfa-eight-characters = 8znakový záložní kód
native-login-mfa-use-authenticator = Použít ověřovací aplikaci
native-login-mfa-use-sms = Získat kód přes SMS
native-login-mfa-use-backup = Použít záložní kód
native-login-mfa-resend-sms = Poslat kód znovu
native-login-sms-sent = Discord vám poslal kód na telefon.
native-login-back-to-login = Zpět na přihlášení
native-login-captcha-title = Počkejte! Jste člověk?
native-login-captcha-subtitle = Potvrďte prosím, že nejste robot
native-login-captcha-cancel = Zrušit
native-login-qr-title = Přihlásit se QR kódem
native-login-qr-detail = Pro přihlášení naskenujte kód mobilní aplikací Discord.
native-login-qr-expired = Platnost kódu vypršela.
native-login-qr-unavailable = QR kód se nepodařilo načíst.
native-login-qr-refresh = Obnovit
native-login-qr-check-your-phone = Podívejte se do telefonu!
native-login-qr-logging-in-as = Přihlašování jako { $name }
native-login-qr-confirm-on-phone = Potvrďte to v telefonu.
native-login-qr-not-me = Nejsem to já, začít znovu
native-login-settings = Nastavení
native-login-more-token = Token relace
native-login-more-web = Webové přihlášení
native-login-token-detail = Vložte token relace, který už máte, například z jiné instalace Serein.
native-login-about-risk = Neoficiální klienti jako Serein mohou ohrozit váš účet Discord.
native-login-about-storage = Zprávy a koncepty se ukládají do mezipaměti v tomto zařízení. Vaše přihlášení je uloženo v úložišti pověření OS.
native-login-web-detail = Otevře přihlašovací stránku Discordu v dočasném okně. Je potřeba pro bezpečnostní klíče a přístupové klíče.
native-login-web-open = Otevřít přihlašovací stránku Discordu

## crates/ui/src/interface_ui.rs
# Context: interface_tree
interface-ui-empty = Tento zásuvný modul zatím nemá co zobrazit.

group-add-title = Přidat přátele do soukromé konverzace
group-add-subtitle = Vyberte přítele, kterého chcete přidat do této skupiny.
group-add-full = Tato skupina dosáhla limitu 10 osob.
group-add-confirm = Přidat přítele

## Settings > Network
network-mode-group = Připojení
network-mode-label = Trasa
network-mode-direct = Přímo
network-mode-direct-description = Připojení bez proxy. Proměnné prostředí pro proxy se ignorují.
network-mode-system = Systémová proxy
network-mode-system-description = Použije proměnné prostředí HTTP_PROXY, HTTPS_PROXY a ALL_PROXY. Soubory PAC nejsou podporovány.
network-mode-auto = Automaticky
network-mode-auto-description = Při spuštění zkusí přímé připojení, potom obcházení DPI a nakonec už spuštěnou proxy Cloudflare WARP.
network-mode-dpi = Obcházení DPI
network-mode-dpi-description = Rozdělí TLS ClientHello a překládá názvy přes HTTPS, jen uvnitř Sereinu. Nepotřebuje ovladače ani administrátorská práva.
network-mode-warp = Cloudflare WARP
network-mode-warp-description = Použije místní režim proxy aplikace WARP. Režim proxy ve WARP nastavte sami; Serein ho nikdy nemění.
network-mode-custom = Vlastní proxy
network-mode-custom-description = Použije proxy SOCKS5 nebo HTTP(S).
network-auto-group = Automatická kontrola
network-auto-status = Stav
network-auto-recheck-action = Zkontrolovat znovu
network-probe-idle = Zatím nezkontrolováno.
network-probe-checking = Zjišťuje se, jak se připojit k Discordu…
network-probe-direct = Připojeno přímo.
network-probe-dpi = Připojeno s obcházením DPI (fragmenty { $size } B).
network-probe-warp = Připojeno přes Cloudflare WARP.
network-probe-failed = Kontrola nedosáhla na Discord žádnou trasou. Serein ponechá dosavadní trasu, nebo Přímo, pokud žádná nebyla.
network-dpi-group = Obcházení DPI
network-dpi-split = Rozdělit TLS ClientHello
network-dpi-split-description = Odešle první TLS handshake ve dvou záznamech a segmentech TCP. Může tak projít některými filtry SNI, název serveru ale neskryje.
network-dpi-chunk = Velikost prvního fragmentu
network-dpi-chunk-description = Počet bajtů v prvním fragmentu, 1 až 64. U většiny poskytovatelů funguje 2 B.
network-doh-enabled = DNS přes HTTPS
network-doh-description = Překládá názvy přes šifrované HTTPS místo DNS vašeho poskytovatele.
network-doh-url = Server DNS přes HTTPS
network-doh-url-description = Ponechte prázdné pro Cloudflare (1.1.1.1).
network-proxy-group = Proxy
network-proxy-url = Adresa proxy
network-warp-url-description = Ponechte prázdné pro výchozí adresu WARP, socks5h://127.0.0.1:40000.
network-proxy-url-description = socks5h://, socks5://, http:// nebo https:// s hostitelem a portem. Uživatelské jméno a heslo zadejte níže.
network-auth-group = Ověření proxy
network-auth-username = Uživatelské jméno
network-auth-password = Heslo
network-auth-save = Uložit přihlašovací údaje
network-auth-remove = Odebrat přihlašovací údaje
network-auth-plain-http = Proxy http:// dostane heslo nešifrované. Pro šifrování použijte https://.
network-auth-apply-first = Před uložením přihlašovacích údajů použijte adresu proxy.
network-auth-ready = Přihlašovací údaje jsou uložené v systémovém úložišti pověření.
network-auth-store-unavailable = Systémové úložiště pověření není dostupné. Požadavky přes proxy jsou pozastavené, dokud nezačne fungovat nebo dokud přihlašovací údaje neodeberete.
network-auth-store-failed = Systémové úložiště pověření se nepodařilo aktualizovat. Požadavky přes proxy jsou pozastavené; zkuste to znovu.
network-auth-demo = Ukázkový režim přihlašovací údaje nečte ani neukládá.
network-auth-busy = Počkejte, až se dokončí aktuální změna přihlašovacích údajů.
network-auth-invalid = Použijte uživatelské jméno o délce 1 až 256 bajtů bez dvojtečky a heslo do 1024 bajtů, obojí bez řídicích znaků. SOCKS5 povoluje u každého nejvýše 255 bajtů a vyžaduje heslo.
network-apply = Použít
network-revert = Vrátit změny
network-isolation-note = Tuto trasu používají jen vlastní připojení Sereinu. Ostatní aplikace ani systémová nastavení sítě se nemění. Hlasová a video data dál používají přímé UDP.
network-error-too-long = Adresa je příliš dlouhá.
network-error-chunk = Velikost fragmentu musí být 1 až 64 bajtů.
network-error-proxy-missing = Zadejte adresu proxy.
network-error-proxy-invalid = Zadejte adresu proxy ve tvaru socks5h://127.0.0.1:1080, bez cesty a přihlašovacích údajů.
network-error-proxy-scheme = Použijte socks5://, socks5h://, http:// nebo https://.
network-error-proxy-port = Port musí být 1 až 65535.
network-error-doh = Server DNS přes HTTPS musí začínat na https://.
network-error-saved = Uložená nastavení sítě jsou neplatná. Požadavky na Discord jsou pozastavené, dokud nepoužijete nová nastavení.
network-error-relay = Serein nemohl spustit místní přeposílání přes proxy a zkouší to znovu. Požadavky na Discord do té doby selžou; pro připojení bez něj zvolte Přímo.
network-captcha-unavailable = Síťová trasa zatím není použitelná, proto se ověřovací stránka neotevřela. Zkontrolujte nastavení Síť a zkuste to znovu.

server-privacy-title = Nastavení soukromí
server-privacy-dms = Přímé zprávy
server-privacy-dms-detail = Povolit přímé zprávy od ostatních členů tohoto serveru
server-privacy-requests = Žádosti o zprávy
server-privacy-requests-detail = Filtrovat zprávy od členů serveru, které možná neznáte.
server-privacy-activity = Sdílet mou aktivitu
server-privacy-activity-detail = Sdílet informace o aktivitě z her a propojených aplikací, které používám, včetně toho, kdy a jak je používám.
server-privacy-joining = Připojování k aktivitě
server-privacy-joining-detail = Povolit uživatelům připojit se k vaší aktivitě na tomto serveru.
server-privacy-done = Hotovo

# Context: folded_messages
timeline-folded-blocked-messages =
    { $count ->
        [one] { $count } blokovaná zpráva
        [few] { $count } blokované zprávy
        [many] { $count } blokované zprávy
       *[other] { $count } blokovaných zpráv
    }
# Context: folded_messages
timeline-folded-ignored-messages =
    { $count ->
        [one] { $count } ignorovaná zpráva
        [few] { $count } ignorované zprávy
        [many] { $count } ignorované zprávy
       *[other] { $count } ignorovaných zpráv
    }
# Context: folded_messages
timeline-folded-messages-show =
    { $count ->
        [one] Zobrazit zprávu
       *[other] Zobrazit zprávy
    }
# Context: folded_messages
timeline-folded-messages-hide =
    { $count ->
        [one] Skrýt zprávu
       *[other] Skrýt zprávy
    }

voice-stream-preview = Náhled streamu
voice-streaming-now = Právě vysílá
voice-preview-hidden-or-unavailable = Náhled je skrytý nebo nedostupný
voice-you-re-streaming = Vysíláte
voice-watch-stream = Sledovat stream
voice-already-streaming-here = V tomto kanálu už vysíláte
voice-already-watching-stream = Tento stream už sledujete
voice-join-before-watching = Před sledováním se připojte k tomuto hlasovému kanálu
voice-stop-watching = Přestat sledovat
voice-stop-watching-before-another = Před otevřením dalšího streamu přestaňte sledovat ten současný
voice-watched-streams-audio = Zvuk sledovaných streamů
voice-screen-share-you-are-watching = Sdílená obrazovka, kterou sledujete
voice-click-to-return-to-grid = Klikněte nebo stiskněte Escape pro návrat do mřížky
voice-click-to-enlarge = Klikněte pro zvětšení
voice-your-screen = Vaše obrazovka
voice-participant = Účastník
voice-stop-receiving-screen-share = Přestat přijímat tuto sdílenou obrazovku
voice-user-screen = Obrazovka uživatele { $name }
voice-view-channel = Zobrazit hlasový kanál
voice-channel-occupancy = Účastníci: { $people } z { $limit }
voice-channel-connected = Připojeno
voice-screen-local-preview = Vaše obrazovka · místní náhled
voice-demo-notice = Ukázkoví účastníci · mikrofon a reproduktory jsou vypnuté.
voice-user-speaking = { $name } · Mluví
voice-deafened-by-server = Ztlumený zvuk serverem
voice-muted-by-server = Ztlumený mikrofon serverem
voice-speaking-unavailable-can-listen = V tomto kanálu nelze mluvit. Stále můžete poslouchat.
voice-push-to-talk-required = K mluvení je zde nutné Push-to-Talk. Zapněte ho v nastavení hlasu.
voice-switch-call-selected-channel = vybraného kanálu
voice-switch-call-title = Přepnout hovor?
voice-switch-call-message = Už jste v jiném hovoru. Opustit ho a připojit se k { $name }?
voice-switch-call-confirm = Přepnout hovor
voice-switch-call-cancel = Zůstat v hovoru
voice-answer-call = Přijmout hovor
voice-start-voice-call = Zahájit hlasový hovor
voice-join-audio-hint = Připojit se ke zvuku. Mikrofon se spustí po zabezpečení hovoru.
voice-join-to-listen-hint = Připojte se k poslechu. V tomto kanálu nelze mluvit.
voice-turn-on-microphone = Zapnout mikrofon
voice-turn-off-microphone = Vypnout mikrofon
voice-voice-settings = Nastavení hlasu
voice-microphone-and-speaker-settings = Nastavení mikrofonu a reproduktorů
voice-turn-off-camera = Vypnout kameru
voice-turn-on-camera = Zapnout kameru
voice-stop-sharing-camera = Přestat sdílet kameru
voice-camera-off-in-preview = V offline náhledu je kamera vypnutá
voice-camera-unavailable-platform = Snímání kamery není na této platformě dostupné
voice-camera-requires-h264 = Kamera vyžaduje podporu H264 na hlasovém serveru
voice-camera-unavailable-permissions = Kamera není s aktuálními oprávněními kanálu dostupná
voice-share-selected-camera = Sdílet vybranou kameru v tomto hovoru
voice-choose-a-camera = Vybrat kameru
voice-more-options = Další možnosti
voice-more-call-options = Další možnosti hovoru
voice-hide-participants = Skrýt účastníky
voice-show-participants = Zobrazit účastníky
voice-hide-participants-detail = Skrýt pruh účastníků pod zvětšeným videem
voice-show-participants-detail = Zobrazit ostatní účastníky pod zvětšeným videem
voice-stop-sharing = Ukončit sdílení
voice-answer = Přijmout
voice-stop-streaming = Ukončit vysílání
voice-panel-preview = Náhled hlasu
voice-panel-call-failed = Hovor selhal
voice-panel-connected = Hlas připojen
voice-panel-connecting = Připojování…
voice-switch-to-this-channel = Přepnout do tohoto hlasového kanálu
voice-stop-sharing-your-screen = Přestat sdílet obrazovku
voice-share-a-screen-or-window = Sdílet obrazovku nebo okno
voice-turn-off-noise-suppression = Vypnout potlačení šumu
voice-turn-on-noise-suppression = Zapnout potlačení šumu
voice-noise-suppression-detail = Potlačení šumu lokálně omezuje zvuky klávesnice, dýchání a ventilátorů.
voice-noise-suppression-unavailable = Potlačení šumu není v tomto sestavení nebo náhledu dostupné.
voice-fullscreen = Celá obrazovka
voice-view-screen-share-fullscreen = Zobrazit tuto sdílenou obrazovku na celé obrazovce
voice-exit-fullscreen = Ukončit celou obrazovku
voice-exit-fullscreen-esc = Ukončit celou obrazovku (Esc)
search-filter-from-help = Odesláno kterýmkoli z vybraných uživatelů
search-filter-in = V
search-filter-in-help = Odesláno v kterémkoli z vybraných kanálů
search-filter-has = Obsahuje
search-filter-has-help = Obsahuje kterýkoli z vybraných typů dat
search-filter-mentions = Zmiňuje
search-filter-mentions-help = Zmiňuje kteréhokoli z vybraných uživatelů
search-filter-author-type = Typ autora
search-filter-author-type-help = Odesláno kterýmkoli z vybraných typů autora
search-filter-pinned-help = Zda je zpráva připnutá, nebo ne
keybinds-section-navigation = Navigace
keybinds-section-messages = Zprávy
keybinds-section-formatting = Formátování textu
keybinds-section-development = Vývoj
keybinds-section-voice = Hlas
keybinds-press-keys = Stiskněte klávesy…
channel-menu-create-text = Textový
channel-menu-create-text-detail = Posílejte zprávy, obrázky a soubory.
channel-menu-create-voice-detail = Trávte čas a povídejte si spolu.
channel-menu-create-announcement = Oznámení
channel-menu-create-announcement-detail = Sdílejte novinky. Vyžaduje komunitní server.
channel-menu-create-forum-detail = Uspořádejte diskuse do samostatných příspěvků.
join-server-join-server-button = Připojit se k serveru
join-server-check-invite = Zkontrolovat pozvánku
join-server-create-title = Vytvořte si server
join-server-create-subtitle = Váš server je místo, kde trávíte čas s přáteli. Vytvořte si vlastní a začněte si povídat.
join-server-audience-title = Řekněte nám o svém serveru víc
join-server-audience-subtitle = Je váš nový server pro pár přátel, nebo pro větší komunitu?
join-server-customize-title = Přizpůsobte si server
join-server-customize-subtitle = Dejte novému serveru název a ikonu. Obojí můžete později změnit.
join-server-skip-question = Přeskočit tuto otázku
messaging-permissions-game-friend-dms = Povolit přátelům ze her posílat zprávy a pozvánky
messaging-permissions-game-dms-all = Zobrazovat všechny soukromé zprávy
server-invites-column-inviter = Zvoucí
server-invites-column-code = Kód pozvánky
server-invites-column-uses = Použití
server-invites-column-expires = Vyprší
server-invites-unknown-inviter = Neznámý zvoucí
server-invites-expired = Vypršelo
server-invite-settings-title = Nastavení odkazu s pozvánkou
server-invite-title = Pozvat přátele na { $name }
server-invite-creating-link = Vytváření odkazu s pozvánkou…
server-invite-create-link-to-share = Vytvořit odkaz ke sdílení
server-invite-creating = Vytváření…
server-invite-create-link = Vytvořit odkaz
server-roles-role-icon = Ikona role
server-roles-discard-title = Zahodit změny role?
server-roles-discard-message = Neuložené změny této role budou ztraceny.
server-roles-delete-this-role = tato role
server-roles-delete-title = Smazat roli?
server-roles-delete-message = Členové přijdou o všechna oprávnění, která { $name } uděluje. Tuto akci nelze vrátit.
server-roles-role-style = Styl role
server-roles-style-solid = Jednobarevný
server-roles-style-gradient = Přechod
server-roles-style-holographic = Holografický
server-roles-role-color = Barva role
server-settings-discard-message = Vaše změny tohoto serveru budou ztraceny.
server-settings-wait-for-save = Před zavřením počkejte na dokončení aktuálního ukládání.
server-integrations-remove-title = Odebrat integraci?
server-integrations-delete-webhook-title = Smazat webhook?
server-integrations-remove-message = Odebráním { $name } se z tohoto serveru odebere i jeho bot a všechny jeho webhooky.
server-integrations-delete-webhook-message = { $name } přestane doručovat zprávy. Sledovaný kanál také přestane posílat příspěvky na tento server.
server-stickers-edit-title = Upravit nálepku
server-stickers-edit-subtitle = Aktualizujte název, popis a související emoji nálepky.
server-stickers-delete-title = Smazat nálepku?
server-stickers-delete-message = Odebrání { $name } nelze vrátit.
server-admin-rename-emoji-title = Přejmenovat emoji
server-admin-rename-emoji-subtitle = Názvy obsahují písmena, číslice a podtržítka.
server-admin-delete-emoji-title = Smazat emoji?
server-admin-delete-emoji-subtitle = Odebrání :{ $name }: nelze vrátit.
server-admin-prune-title = Pročistit členy
server-admin-prune-subtitle = Odebere neaktivní členy, kteří nemají žádné další role.
window-maximize = Maximalizovat
extensions-ui-create-theme = Vytvořit motiv
extensions-ui-import-package = Importovat balíček…
extensions-ui-install-theme = Nainstalovat motiv
extensions-ui-use-theme = Použít motiv
extensions-ui-edit-theme = Upravit motiv
extensions-ui-preview-not-loaded = Náhled není načtený
extensions-ui-preview-unavailable = Náhled není dostupný
archives-kind-public = Veřejná
archives-kind-joined-private = Soukromá, ke kterým jste se připojili
archives-kind-private = Soukromá
typing-verb =
    { $count ->
        [one] {" "}píše…
       *[other] {" "}píšou…
    }
typing-someone = Někdo píše…
typing-people =
    { $count ->
        [one] { $count } člověk píše…
        [few] { $count } lidé píšou…
       *[other] { $count } lidí píše…
    }
typing-and = {" "}a{" "}
typing-and-others =
    { $count ->
        [one] {" "}a { $count } další
        [few] {" "}a { $count } další
       *[other] {" "}a { $count } dalších
    }
notifications-friend-requests =
    { $count ->
        [one] { $count } žádost o přátelství
        [few] { $count } žádosti o přátelství
       *[other] { $count } žádostí o přátelství
    }
notifications-message-requests =
    { $count ->
        [one] { $count } žádost o zprávu
        [few] { $count } žádosti o zprávu
       *[other] { $count } žádostí o zprávu
    }
embeds-open-video = Otevřít video…
forum-settings-select-emoji = Vybrat emoji
attachments-gallery-previous = Předchozí (←)
attachments-gallery-next = Další (→)
search-jump = Přejít
pending-sending-message = Odesílání zprávy…
slash-builtin-gif = Hledat animované GIFy.
slash-builtin-me = Zobrazit text se zdůrazněním.
slash-builtin-msg = Napsat uživateli.
slash-builtin-shrug = Přidat ke zprávě pokrčení ramen.
slash-builtin-spoiler = Obalit text značkami spoileru.
slash-builtin-sticker = Hledat ve vašich nálepkách.
slash-builtin-tableflip = Přidat ke zprávě převrácený stůl.
slash-builtin-unflip = Postavit stůl zpátky.
slash-commands-built-in = Vestavěné
slash-commands-all-commands = Všechny příkazy
slash-commands-waiting-for-application = Čekání na aplikaci…
slash-commands-unavailable-arguments-kept = Tento příkaz není dostupný. Vaše argumenty zůstanou zachovány.
slash-commands-optional-detail = { $detail } · Volitelné
slash-commands-no-commands-match = Žádné odpovídající příkazy
avatars-group-label = Skupina { $name }
avatars-server-label = Server { $name }
avatars-view-profile = Zobrazit profil uživatele { $name }
channel-permissions-role-fallback = Role { $id }
channel-permissions-member-fallback = Člen { $id }
markdown-code-block-label = Blok kódu: { $code }
markdown-code-block-label-language = Blok kódu ({ $language }): { $code }
markdown-emoji-details = Zobrazit podrobnosti emoji: { $name }
mentions-role-label = @{ $name }, role
mentions-emoji-from-server = { $name } ze serveru { $server }
timeline-earlier-message-view-original = Dřívější zpráva · Zobrazit originál
timeline-unsupported-message-type = Nepodporovaný typ zprávy { $kind } · Náhled není dostupný
timeline-poll-preview-unavailable = Anketa · Náhled není dostupný
timeline-sticker-preview-unavailable = Nálepka · Náhled není dostupný
timeline-components-preview-unavailable = Komponenty · Náhled není dostupný
keybinds-unassigned = Nepřiřazeno
local-time-a-few-seconds = několik sekund
local-time-a-minute = minutu
local-time-an-hour = hodinu
local-time-hours =
    { $count ->
        [one] { $count } hodinu
        [few] { $count } hodiny
       *[other] { $count } hodin
    }
local-time-a-day = den
local-time-a-month = měsíc
local-time-months =
    { $count ->
        [one] { $count } měsíc
        [few] { $count } měsíce
       *[other] { $count } měsíců
    }
local-time-a-year = rok
local-time-years =
    { $count ->
        [one] { $count } rok
        [few] { $count } roky
       *[other] { $count } let
    }
local-time-in = za { $amount }
local-time-ago = { $amount } nazpět
server-admin-error-emoji-preparing = Počkejte, až se aktuální obrázky emoji připraví nebo nahrají.
server-admin-error-finish-uploads = Nejdřív dokončete aktuální nahrávání. Vyberte najednou nejvýše 10 obrázků.
server-admin-error-unsaved-navigation = Před otevřením konverzace uložte nebo zahoďte změny nastavení serveru.
server-admin-error-emoji-limits = Vybrané obrázky překračují limity pro nahrávání emoji.
server-admin-error-emoji-upload = Toto emoji nelze nahrát. Zkontrolujte jeho název, volné sloty a svá oprávnění.
server-admin-prune-members-removed =
    { $count ->
        [one] Byl by odebrán { $count } člen.
        [few] Byli by odebráni { $count } členové.
       *[other] Bylo by odebráno { $count } členů.
    }
server-roles-error-move = Tuto roli nelze přesunout. Znovu načtěte role a zkontrolujte svá oprávnění.
server-roles-error-save = Tuto roli se nepodařilo uložit. Zkontrolujte název, oprávnění a svou hierarchii rolí.
server-roles-error-members = Členy role se nepodařilo načíst. Obnovte nebo změňte hledání a zkuste to znovu.
server-roles-manage-members-count = Spravovat členy ({ $count })
server-settings-error-icon-too-large = Připravená ikona je příliš velká.
server-settings-error-invalid-profile = Použijte název serveru o délce 2–100 znaků, popis nejvýše 300 znaků a platné vlastnosti bez řídicích znaků.
server-settings-error-save = Tyto změny se nepodařilo uložit. Zkontrolujte vybrané kanály, znovu se připojte nebo znovu načtěte nastavení serveru a zkuste to znovu.
slash-commands-error-free-draft-space = Než vyberete příkaz, uvolněte v konceptu trochu místa.
slash-commands-matching = Příkazy odpovídající /{ $query }
channel-menu-preferences-full = Uložené předvolby kanálů jsou plné. Odeberte oblíbený nebo připnutý kanál, nebo rozbalte kategorii.
channel-menu-updating-settings = Aktualizace nastavení kanálu…
channel-menu-action-not-started = Akci kanálu se nepodařilo spustit.
server-integrations-error-update = Integrace se nepodařilo aktualizovat. Zkontrolujte svá oprávnění a připojení a pak obnovte.
server-integrations-webhook-count =
    { $count ->
        [one] { $count } webhook
        [few] { $count } webhooky
       *[other] { $count } webhooků
    }
server-integrations-unknown-channel = Neznámý kanál
group-menu-error-icon-too-large = Ikona skupiny překračuje limit velikosti
join-server-error-icon-too-large = Připravená ikona je příliš velká
server-stickers-error-too-large = Připravená nálepka překračuje 512 KB
components-button-fallback = Tlačítko
embeds-soundcloud-track = Skladba SoundCloud
guild-folders-server-folder = Složka serverů
profiles-activity-artwork = Obrázek aktivity { $name }
profiles-activity-remaining = Zbývá { $time }
profiles-game-fallback = Hra { $id }
profiles-activity-badge = Odznak aktivity
profiles-server-tag-badge = Odznak štítku serveru
composer-game-icon = Hra
screen-source-kind-screen = Obrazovka
screen-source-kind-system-dialog = Systémový dialog oprávnění
search-filters-error-choose-user = Vyberte uživatele z návrhů.
search-filters-error-choose-channel = Vyberte kanál z návrhů.
search-filters-error-date = Zadejte data ve formátu RRRR-MM-DD, pozdější než 1. ledna 2015.
stickers-from-source = z { $source }
stickers-add-sticker = Přidat nálepku
stickers-recently-used = Nedávno použité
switcher-friend = Přítel
server-audit-log-unknown-time = Neznámý čas
server-audit-log-yesterday = Včera
server-audit-log-date-at-time = { $date } v { $time }
server-audit-log-reason = Důvod: { $reason }
server-audit-log-with-code = S kódem { $code }
server-audit-log-for-channel = Pro kanál #{ $channel }
server-audit-log-unlimited-uses = S neomezeným počtem použití
server-audit-log-limited-uses =
    { $count ->
        [one] S limitem { $count } použití
        [few] S limitem { $count } použití
       *[other] S limitem { $count } použití
    }
server-audit-log-never-expires = Která nikdy nevyprší
server-audit-log-expires-days =
    { $count ->
        [one] Která vyprší po { $count } dni
        [few] Která vyprší po { $count } dnech
       *[other] Která vyprší po { $count } dnech
    }
server-audit-log-expires-hours =
    { $count ->
        [one] Která vyprší po { $count } hodině
        [few] Která vyprší po { $count } hodinách
       *[other] Která vyprší po { $count } hodinách
    }
server-audit-log-expires-seconds =
    { $count ->
        [one] Která vyprší po { $count } sekundě
        [few] Která vyprší po { $count } sekundách
       *[other] Která vyprší po { $count } sekundách
    }
server-audit-log-temporary-membership-on = Se zapnutým dočasným členstvím
server-audit-log-temporary-membership-off = S vypnutým dočasným členstvím
server-audit-log-removed = Odebráno { $field }: { $value }
server-audit-log-not-provided = Neuvedeno
voice-stop-watching-this-stream = Přestat sledovat tento stream
voice-connecting-to-stream = Připojování ke streamu…
voice-screen-share-requirements = Sdílení obrazovky vyžaduje připojený hovor a oprávnění k videu na podporovaném počítači.
markdown-unknown-game = Neznámá hra ({ $id })
markdown-user-fallback = Uživatel { $id }
markdown-copy-code = Kopírovat kód
mentions-unknown-channel = Neznámý kanál ({ $id })
pending-uploading-file = Nahrávání { $name }
pending-uploading-files =
    { $count ->
        [one] Nahrávání { $count } souboru
        [few] Nahrávání { $count } souborů
       *[other] Nahrávání { $count } souborů
    }
pending-preparing-upload-size = Příprava nahrávání · { $size }
pending-preparing-upload = Příprava nahrávání…
timeline-new-messages-divider = Nové zprávy
timeline-message-label = Zpráva od { $name }. Tab pro akce.
timeline-message-label-mentioned = Zpráva od { $name }. Zmiňuje vás. Tab pro akce.
extensions-capability-rich-presence = Zveřejňovat vlastní aktivitu, když je zapnuté sdílení aktivity
extensions-capability-image-sharing = Povolit výslovný výběr obrázků emoji a nálepek jako příloh
extensions-capability-appearance = Upravovat barvy aplikace, typografii a styl ovládacích prvků
extensions-capability-message-events = Číst živé události zpráv a text v aktivní konverzaci
extensions-capability-selected-message = Číst zprávu, kterou zvolím pro akci
extensions-capability-context-menus = Přidávat akce do nabídek uživatelů, kanálů, serverů a rolí
extensions-capability-interface-tweaks = Měnit vzhled nebo chování částí rozhraní
extensions-capability-interface-ui = Nahradit hlavní panely vlastním seznamem řádků pluginu
extensions-capability-start-screen = Nahradit logo a text úvodní obrazovky obrázky a textem pluginu, na tomto zařízení před přihlášením
extensions-capability-local-messages = Zobrazit soukromý náhled zprávy v aktuální konverzaci
extensions-capability-background-effects = Měnit má nastavení oznámení a ztlumení bez ptaní pokaždé
extensions-capability-message-alternatives = Zobrazovat alternativní text s možností přepnutí zpět; s událostmi zpráv číst text, který se objeví v otevřené konverzaci
extensions-capability-composer = Číst můj koncept a navrhovat změny textu
extensions-capability-composer-status = Číst změny konceptu a zobrazovat krátký stavový text vedle editoru
extensions-capability-storage = Ukládat až 1 MiB místních dat pro tento účet
extensions-capability-app-context = Číst podrobnosti mého účtu a aktuální konverzace
extensions-capability-account-profile = Číst můj načtený profil včetně popisu a zájmen
extensions-capability-guild-directory = Číst názvy a identifikátory mých načtených serverů
extensions-capability-channel-details = Číst metadata, příjemce a oprávnění aktuálního kanálu
extensions-capability-data-events = Přijímat změny samostatně udělených dat účtu a konverzací
extensions-capability-message-content = Číst text načtených vložených obsahů, nálepky a metadata odkazů na zprávy
extensions-capability-forum-data = Číst načtené souhrny fór a vláken
extensions-capability-conversation-activity = Číst, kdo právě píše, a načtená připnutí; sledovat reakce
extensions-capability-channel-metadata = Číst načtená témata kanálů, kategorie, podrobnosti vláken a oprávnění
extensions-capability-member-details = Číst načtené členy serveru, role a serverové profily
extensions-capability-channel-directory = Číst seznam načtených čitelných konverzací
extensions-capability-message-details = Číst načtené odpovědi, zmínky, metadata příloh a reakce zpráv
extensions-capability-relationships = Číst mé načtené přátele, žádosti a blokované i ignorované uživatele
extensions-capability-timeline = Číst načtené zprávy v aktivní konverzaci
extensions-capability-members = Číst načtené členy aktivní konverzace
extensions-capability-presence = Číst načtený stav přítomnosti uživatelů
extensions-capability-voice-state = Číst stav hovoru a lidi ve viditelných hlasových kanálech, včetně jmen, ztlumení mikrofonu i zvuku a mluvení
extensions-capability-read-state = Číst počty nepřečtených zpráv a zmínek v aktivní konverzaci
extensions-capability-local-settings = Číst místní nastavení čtení a navrhovat změny ke schválení
extensions-capability-notification-settings = Číst místní nastavení zvuků a oznámení a navrhovat změny ke schválení
extensions-capability-message-send = Navrhovat odeslání zpráv ke schválení
extensions-capability-message-manage = Navrhovat úpravu, smazání nebo připnutí zpráv ke schválení
extensions-capability-reactions-control = Navrhovat přidání nebo odebrání mých reakcí ke schválení
extensions-capability-read-state-control = Navrhovat označení konverzací jako přečtených nebo nepřečtených ke schválení
extensions-capability-threads-control = Navrhovat vytváření a správu vláken nebo příspěvků ve fóru ke schválení
extensions-capability-channel-control = Navrhovat změny kanálů, kategorií, skupinových konverzací a ztlumení ke schválení
extensions-capability-server-control = Navrhovat změny nastavení serveru, pozvánek, emoji a členství ke schválení
extensions-capability-role-control = Navrhovat změny rolí serveru ke schválení
extensions-capability-moderation-control = Navrhovat akce s rolemi, přezdívkami, vyhozením a pročištěním členů ke schválení
extensions-capability-media-control = Navrhovat změny kamery, sdílení obrazovky a místních médií ke schválení
extensions-capability-action-feedback = Dozvědět se, zda Serein přijal potvrzenou akci aplikace
extensions-capability-data-queries = Žádat a číst omezené výsledky hledání, připnutí, vláken, členů, profilů a GIFů
extensions-capability-messaging-settings = Číst a navrhovat změny soukromí zpráv účtu ke schválení
extensions-capability-guild-folders = Číst a navrhovat změny složek serverů ke schválení
extensions-capability-relationship-control = Navrhovat změny přátel, blokování, přezdívek a poznámek ke schválení
extensions-capability-account-control = Číst vlastní předvolby přítomnosti a sdílení aktivity; navrhovat změny účtu ke schválení
extensions-capability-audio-settings = Číst předvolby zvuku; navrhovat změny nastavení zvuku a hlasitosti účastníků a streamů ke schválení
extensions-capability-voice-connect = Navrhovat připojení, prozvonění nebo odmítnutí hovorů ke schválení
extensions-capability-camera-control = Navrhovat zapnutí nebo vypnutí mé kamery ke schválení
extensions-capability-navigation = Navrhovat otevření konverzací, profilů, hledání a zobrazení aplikace
extensions-capability-local-notices = Navrhovat místní upozornění ke schválení
extensions-capability-clipboard-write = Navrhovat text do schránky ke schválení
extensions-capability-voice-control = Navrhovat ztlumení mikrofonu či zvuku v hovoru, odchod nebo sledování streamu ke schválení
extensions-capability-app-events = Přijímat události životního cyklu a navigace aplikace, dokud je zapnuto
extensions-capability-deleted-messages = Uchovávat načtené smazané zprávy v paměti relace, dokud je zapnuto
extensions-capability-external-navigation = Navrhovat otevření externího odkazu HTTPS v prohlížeči ke schválení
extension-app-on = zapnuto
extension-app-off = vypnuto
extension-app-none = žádné
extension-app-request-message-search =
    Hledat v aktuální konverzaci:
    { $query }
extension-app-request-pins = Načíst připnuté zprávy v aktuální konverzaci
extension-app-request-member-search =
    Hledat členy v kanálu { $channel }:
    { $query }
extension-app-request-profile = Načíst profil uživatele { $user }
extension-app-request-gif-results = Načíst výsledky GIFů pro { $query }
extension-app-request-gif-categories = Načíst kategorie GIFů
extension-app-set-messaging-settings = Změnit nastavení soukromí zpráv účtu
extension-app-set-guild-folders = Nahradit rozvržení složek serverů účtu
extension-app-open-join-server = Otevřít připojení k serveru pro pozvánku { $invite }
extension-app-send-server-invite = Poslat pozvánku na server { $server } příteli { $user }
extension-app-open-group-editor = Otevřít nastavení skupinové konverzace pro kanál { $channel }
extension-app-open-external-link =
    Otevřít tuto externí URL v prohlížeči:
    { $url }
extension-app-send-message =
    Odeslat zprávu do kanálu { $channel }:
    { $content }
extension-app-send-reply =
    Odpovědět na zprávu { $message } v kanálu { $channel } (zmínit autora: { $mention }):
    { $content }
extension-app-send-sticker = Poslat nálepku { $sticker } do kanálu { $channel }
extension-app-forward-message =
    Přeposlat zprávu { $message } z kanálu { $channel } do: { $targets }
    Poznámka: { $note }
extension-app-edit-message =
    Nahradit zprávu { $message } v kanálu { $channel } textem:
    { $content }
extension-app-delete-message = Trvale smazat zprávu { $message } v kanálu { $channel }. Tuto akci nelze vrátit.
extension-app-add-reaction = Přidat vaši reakci { $emoji } ke zprávě { $message } v kanálu { $channel }
extension-app-remove-reaction = Odebrat vaši reakci { $emoji } ze zprávy { $message } v kanálu { $channel }
extension-app-pin-message = Připnout zprávu { $message } v kanálu { $channel }
extension-app-unpin-message = Odepnout zprávu { $message } v kanálu { $channel }
extension-app-mark-read = Označit kanál { $channel } jako přečtený po zprávu { $message }
extension-app-mark-unread = Označit kanál { $channel } jako nepřečtený od zprávy { $message }
extension-app-mark-channel-read = Označit kanál { $channel } jako přečtený
extension-app-mark-server-read = Označit server { $server } jako přečtený
extension-app-jump-to-unread = Otevřít nepřečtené zprávy aktuální konverzace
extension-app-create-thread =
    Vytvořit vlákno v kanálu { $channel }:
    { $name }
    Úvodní zpráva: { $starter }
extension-app-create-forum-post =
    Zveřejnit příspěvek v kanálu { $channel }:
    { $title }
    { "" }
    { $content }
extension-app-archive-thread = Archivovat vlákno { $thread }
extension-app-unarchive-thread = Obnovit vlákno { $thread } z archivu
extension-app-lock-thread = Zamknout vlákno { $thread }
extension-app-unlock-thread = Odemknout vlákno { $thread }
extension-app-follow-thread = Sledovat vlákno { $thread }
extension-app-unfollow-thread = Přestat sledovat vlákno { $thread }
extension-app-pin-forum-post = Připnout příspěvek ve fóru { $thread }
extension-app-unpin-forum-post = Odepnout příspěvek ve fóru { $thread }
extension-app-rename-thread =
    Přejmenovat vlákno { $thread }:
    { $name }
extension-app-open-friend-dm = Otevřít přímé zprávy s přítelem { $user }
extension-app-set-friend-nickname =
    Nastavit přezdívku přítele { $user } (prázdné ji smaže):
    { $text }
extension-app-set-user-note =
    Nahradit vaši poznámku k uživateli { $user } (prázdné ji smaže):
    { $text }
extension-app-add-friend =
    Poslat žádost o přátelství uživateli:
    { $username }
extension-app-remove-friend = Odebrat uživatele { $user } z přátel
extension-app-accept-friend-request = Přijmout žádost o přátelství od uživatele { $user }
extension-app-reject-friend-request = Odmítnout žádost o přátelství od uživatele { $user }
extension-app-block-user = Zablokovat uživatele { $user }
extension-app-unblock-user = Odblokovat uživatele { $user }
extension-app-enable-activity-sharing = Zapnout sdílení zjištěné herní aktivity
extension-app-disable-activity-sharing = Vypnout sdílení zjištěné herní aktivity
extension-app-change-profile = Změnit váš profil Discord:
extension-app-bio = Popis (prázdný ho smaže)
extension-app-pronouns = Zájmena (prázdné je smaže)
extension-app-accent-color = Barva zvýraznění
extension-app-clear-display-name = Smazat zobrazované jméno
extension-app-clear-accent-color = Smazat barvu zvýraznění
extension-app-change-status = Změnit váš stav:
extension-app-custom-status = Vlastní stav (prázdný ho smaže)
extension-app-clear-after = Smazat po sekundách (0 znamená nikdy)
extension-app-change-audio-settings = Změnit nastavení zvuku zařízení:
extension-app-input-gain = Zesílení vstupu (%)
extension-app-output-gain = Zesílení výstupu (%)
extension-app-automatic-gain = Automatické zesílení
extension-app-microphone-sensitivity = Citlivost mikrofonu (dBFS)
extension-app-microphone-always-open = Citlivost mikrofonu: vždy otevřený
extension-app-change-participant-audio = Změnit místní zvuk účastníka { $user }:
extension-app-volume = Hlasitost (%)
extension-app-locally-muted = Místně ztlumeno
extension-app-change-stream-audio = Změnit místní zvuk sdílené obrazovky:
extension-app-muted = Ztlumeno
extension-app-watch-stream = Sledovat aktuální stream účastníka { $user }
extension-app-stop-watching = Přestat sledovat aktuální stream
extension-app-decline-call = Odmítnout příchozí hovor v kanálu { $channel }
extension-app-join-voice =
    Připojit se k hlasu v kanálu { $channel }
    Prozvonit příjemce: { $ring }
    Ztlumený mikrofon: { $muted }
    Ztlumený zvuk: { $deafened }
    Připojení se zapnutým mikrofonem může přenášet váš zvuk. Přepnutí hovoru také vyžaduje nativní potvrzení přepnutí.
extension-app-enable-camera = Zapnout kameru v aktuálním hovoru. Vaše video bude sdíleno s účastníky hovoru.
extension-app-disable-camera = Vypnout kameru v aktuálním hovoru
extension-app-open-attachment-picker = Otevřít systémový výběr souborů pro přiložení souborů v kanálu { $channel }
extension-app-unchanged = beze změny
extension-app-select-audio-devices =
    Vybrat místní zvuková zařízení
    Mikrofon: { $input }
    Reproduktory: { $output }
extension-app-refresh-media-devices = Obnovit místní mikrofony, reproduktory a kamery
extension-app-select-camera = Vybrat místní kameru: { $device }
extension-app-system-default = výchozí v systému
extension-app-open-screen-share-picker = Otevřít nativní výběr sdílení obrazovky pro aktuální hovor
extension-app-stop-screen-share = Přestat sdílet obrazovku v aktuálním hovoru
extension-app-channel-mute-off = Vypnout ztlumení kanálu { $channel }
extension-app-channel-mute-forever = Ztlumit kanál { $channel } natrvalo
extension-app-channel-mute-seconds = Ztlumit kanál { $channel } na { $seconds } s
extension-app-channel-notifications = Nastavit úroveň oznámení { $level } pro kanál { $channel }
extension-app-hide-muted-channels = Skrýt ztlumené kanály na serveru { $server }
extension-app-show-muted-channels = Zobrazit ztlumené kanály na serveru { $server }
extension-app-notify-all = oznamovat všechny zprávy
extension-app-notify-mentions = oznamovat jen zmínky
extension-app-notify-nothing = neoznamovat nic
extension-app-notify-default = použít výchozí oznámení serveru
extension-app-mute = ztlumit
extension-app-unmute = zrušit ztlumení
extension-app-suppress-everyone = potlačit @everyone a @here
extension-app-allow-everyone = povolit @everyone a @here
extension-app-suppress-roles = potlačit zmínky rolí
extension-app-allow-roles = povolit zmínky rolí
extension-app-server-notifications = Na serveru { $server }: { $changes }
extension-app-create-channel =
    Vytvořit kanál typu { $kind } na serveru { $server }:
    { $name }
extension-app-create-category =
    Vytvořit kategorii na serveru { $server }:
    { $name }
extension-app-duplicate-channel =
    Duplikovat kanál { $channel } jako:
    { $name }
extension-app-edit-channel =
    Upravit kanál { $channel }:
    Název: { $name }
    Téma: { $topic }
extension-app-delete-channel = Trvale smazat kanál { $channel }. Tuto akci nelze vrátit.
extension-app-move-channel = Přesunout kanál { $channel } pod { $parent } na pozici { $position }
extension-app-automatic = automaticky
extension-app-create-server-invite =
    Vytvořit pozvánku na server { $server }
    Kanál: { $channel }
    Vyprší po: { $seconds } s
    Maximální počet použití: { $uses }
    Dočasné členství: { $temporary }
extension-app-leave-server = Opustit server { $server }. Bude odebrán z vašeho účtu.
extension-app-update-server-settings = Změnit nastavení serveru { $server }
extension-app-create-role = Vytvořit roli na serveru { $server }: { $name }
extension-app-new-role = nová role
extension-app-edit-role = Upravit roli { $role } na serveru { $server }
extension-app-delete-role = Trvale smazat roli { $role } ze serveru { $server }. Tuto akci nelze vrátit.
extension-app-move-role = Přesunout roli { $role } na serveru { $server } na pozici { $position }
extension-app-assign-member-role = Přidělit roli { $role } členovi { $user } na serveru { $server }
extension-app-remove-member-role = Odebrat roli { $role } členovi { $user } na serveru { $server }
extension-app-set-member-nickname =
    Nastavit přezdívku člena { $user } na serveru { $server }:
    { $nickname }
extension-app-kick-member = Vyhodit člena { $user } ze serveru { $server }. Okamžitě ztratí přístup.
extension-app-prune-members = Pročistit členy neaktivní { $days } dní na serveru { $server }
extension-app-preview-prune-members = Náhled pročištění členů neaktivních { $days } dní na serveru { $server }
extension-app-show-member-list = Zobrazit seznam členů na serveru { $server }
extension-app-hide-member-list = Skrýt seznam členů na serveru { $server }
extension-app-rename-emoji = Přejmenovat emoji { $emoji } na serveru { $server } na { $name }
extension-app-delete-emoji = Trvale smazat emoji { $emoji } ze serveru { $server }. Tuto akci nelze vrátit.
extension-app-leave-group = Opustit skupinovou konverzaci { $channel }
extension-app-rename-group =
    Přejmenovat skupinovou konverzaci { $channel }:
    { $name }
extension-app-close-dm = Zavřít přímou konverzaci { $channel }
extension-app-mute-conversation = Ztlumit konverzaci { $channel }
extension-app-unmute-conversation = Zrušit ztlumení konverzace { $channel }
extension-app-navigate = Otevřít kanál { $channel }
extension-app-home = Otevřít Přátelé / Domů
extension-app-open-profile = Otevřít profil uživatele { $user }
extension-app-jump-to-message = Otevřít zprávu { $message } v kanálu { $channel }
extension-app-search =
    Hledat v této konverzaci:
    { $query }
extension-app-notice =
    Zobrazit toto místní upozornění:
    { $text }
extension-app-copy-text =
    Nahradit text ve schránce textem:
    { $text }
extension-app-set-voice = Nastavit aktuální hovor na: { $muted } a { $deafened }
extension-app-muted-state = mikrofon ztlumen
extension-app-unmuted-state = mikrofon zapnut
extension-app-deafened-state = zvuk ztlumen
extension-app-undeafened-state = zvuk zapnut
extension-app-leave-voice = Opustit aktuální hlasový hovor
extension-app-change-local-settings = Změnit místní nastavení čtení:
extension-app-show-members = Zobrazit členy
extension-app-hide-media-links = Skrýt odkazy na média
extension-app-scroll-speed = Rychlost posouvání
extension-app-change-notification-settings = Změnit místní nastavení oznámení:
extension-app-sound-volume = Hlasitost zvuků
extension-app-sound-new-message = Zvuk nové zprávy
extension-app-sound-current-channel = Zvuk aktuálního kanálu
extension-app-sound-incoming-ring = Příchozí vyzvánění
extension-app-sound-outgoing-ring = Odchozí vyzvánění
extension-app-sound-disable = Vypnout zvuky
extension-app-sound-unread-badge = Odznak nepřečtených
extension-app-sound-mute = Zvuk ztlumení mikrofonu
extension-app-sound-unmute = Zvuk zapnutí mikrofonu
extension-app-sound-deafen = Zvuk ztlumení zvuku
extension-app-sound-undeafen = Zvuk zapnutí zvuku
extension-app-sound-camera-on = Zvuk zapnutí kamery
extension-app-sound-screen-share = Zvuk sdílení obrazovky
extension-app-sound-user-join = Zvuk připojení uživatele
extension-app-sound-user-leave = Zvuk odchodu uživatele
extension-app-apply-delete-message = Použít: Smazat zprávu
extension-app-apply-send-message = Použít: Odeslat zprávu
extension-app-apply-join-call = Použít: Připojit se k hovoru
extension-app-apply-enable-camera = Použít: Zapnout kameru
extension-app-apply-open-external-link = Použít: Otevřít externí odkaz
extension-app-apply-confirm-action = Použít: Potvrdit akci
extension-app-apply-copy-text = Použít: Kopírovat text
extension-app-apply-show-notice = Použít: Zobrazit upozornění
extension-app-apply-change-call-audio = Použít: Změnit zvuk hovoru
extension-app-apply-leave-call = Použít: Opustit hovor
extension-app-apply-change-settings = Použít: Změnit nastavení
extension-app-apply-change-notifications = Použít: Změnit oznámení
extension-app-apply-search = Použít: Hledat
extension-app-apply-open-view = Použít: Otevřít zobrazení
extension-app-open-view-friends = Otevřít Přátelé / Domů
extension-app-open-view-search = Otevřít hledání v konverzaci
extension-app-open-view-pins = Otevřít připnuté zprávy
extension-app-open-view-members = Otevřít členy konverzace
extension-app-open-view-threads = Otevřít vlákna
extension-app-open-view-settings = Otevřít obecná nastavení
extension-app-open-view-account = Otevřít nastavení účtu
extension-app-open-view-profile-settings = Otevřít nastavení profilu
extension-app-open-view-appearance = Otevřít nastavení vzhledu
extension-app-open-view-messaging-permissions = Otevřít nastavení oprávnění zpráv
extension-app-open-view-notifications = Otevřít nastavení oznámení
extension-app-open-view-activity = Otevřít nastavení aktivity
extension-app-open-view-extensions = Otevřít nastavení rozšíření
extension-app-open-view-themes = Otevřít nastavení motivů
extension-app-open-view-voice-settings = Otevřít nastavení hlasu
extension-app-open-view-keybinds = Otevřít nastavení klávesových zkratek
extension-app-open-view-storage = Otevřít nastavení dat a soukromí
extension-app-open-view-updates = Otevřít nastavení aktualizací
extension-app-background-change-failed = Změna na pozadí od { $plugin } nebyla použita: { $error }
extensions-ui-menu-action-discarded = Akce nabídky byla zahozena, protože se změnil účet.
extensions-ui-background-changes-dropped = Změny na pozadí od { $id } byly zahozeny: čeká jich příliš mnoho
extensions-ui-result-discarded = Výsledek byl zahozen, protože se změnila konverzace nebo koncept.
extensions-ui-busy = Rozšíření jsou zaneprázdněná. Zkuste to znovu po dokončení aktuální akce.
extensions-ui-disable = Vypnout
extensions-ui-extension-tool = Nástroj rozšíření
extensions-ui-rich-presence-subtitle = Vytvořte svou aktivitu, prohlédněte si náhled a pak ji použijte.
extensions-ui-draft-changed = Koncept se změnil nebo návrh překračuje limit konceptu.
extension-error-invalid-identifier = Neplatný identifikátor
extension-error-this-action-is-no-longer-available-refresh-the = Tato akce už není dostupná; obnovte data aplikace
extension-error-the-friend-is-unavailable-or-server-settings-need = Přítel není dostupný nebo nastavení serveru vyžaduje pozornost
extension-error-opening-this-direct-conversation-is-no-longer-available = Tuto přímou konverzaci už nelze otevřít
extension-error-this-user-is-not-available-in-the-current = Tento uživatel není v aktuální relaci dostupný
extension-error-invalid-presence-status = Neplatný stav přítomnosti
extension-error-system-clock-is-unavailable = Systémové hodiny nejsou dostupné
extension-error-system-clock-is-out-of-range = Systémové hodiny jsou mimo rozsah
extension-error-expiry-is-out-of-range = Vypršení je mimo rozsah
extension-error-invalid-presence-preferences = Neplatné předvolby přítomnosti
extension-error-invalid-microphone-profile = Neplatný profil mikrofonu
extension-error-invalid-suppression-mode = Neplatný režim potlačení
extension-error-invalid-microphone-processing-settings = Neplatné nastavení zpracování mikrofonu
extension-error-there-is-no-active-voice-call = Není aktivní žádný hlasový hovor
extension-error-this-remote-participant-is-no-longer-in-the = Tento účastník už v hovoru není
extension-error-the-local-participant-mute-limit-has-been-reached = Byl dosažen limit místně ztlumených účastníků
extension-error-there-is-no-watched-stream = Nesledujete žádný stream
extension-error-the-selected-conversation-is-no-longer-available = Vybraná konverzace už není dostupná
extension-error-the-microphone-is-no-longer-available = Mikrofon už není dostupný
extension-error-the-speaker-device-is-no-longer-available = Reproduktor už není dostupný
extension-error-the-camera-is-no-longer-available = Kamera už není dostupná
extension-error-screen-sharing-is-unavailable-in-the-current-call = Sdílení obrazovky není v aktuálním hovoru dostupné
extension-error-there-is-no-active-screen-share = Není aktivní žádné sdílení obrazovky
extension-error-this-stream-is-no-longer-available = Tento stream už není dostupný
extension-error-this-incoming-call-is-no-longer-available = Tento příchozí hovor už není dostupný
extension-error-the-selected-conversation-changed-or-is-no-longer = Vybraná konverzace se změnila nebo už není přístupná
extension-error-invalid-custom-emoji-name = Neplatný název vlastního emoji
extension-error-invalid-reaction-emoji = Neplatné emoji reakce
extension-error-invalid-pin-cursor = Neplatný kurzor připnutí
extension-error-the-pin-cursor-changed-request-the-current-page = Kurzor připnutí se změnil; vyžádejte si aktuální stránku znovu
extension-error-invalid-archive-cursor = Neplatný kurzor archivu
extension-error-this-user-is-not-known-in-the-current = Tento uživatel není v aktuální relaci znám
extension-error-profile-is-unavailable = Profil není dostupný
extension-error-gif-search-is-unavailable = Hledání GIFů není dostupné
extension-error-messaging-settings-are-unavailable = Nastavení zpráv není dostupné
extension-error-server-folders-are-unavailable = Složky serverů nejsou dostupné
extension-error-the-server-folder-layout-changed-run-the-extension = Rozvržení složek serverů se změnilo; spusťte rozšíření znovu
extension-error-server-administration-is-unavailable-with-the-current-permissions = Správa serveru není s aktuálními oprávněními dostupná
extension-error-sending-is-unavailable-or-exceeds-the-input-budget = Odesílání není dostupné nebo překračuje limit vstupu
extension-error-replying-is-unavailable-or-exceeds-the-input-budget = Odpovídání není dostupné nebo překračuje limit vstupu
extension-error-this-sticker-is-unavailable-in-the-current-conversation = Tato nálepka není v aktuální konverzaci dostupná
extension-error-this-conversation-is-no-longer-accessible = Tato konverzace už není přístupná
extension-error-marking-this-message-unread-is-unavailable = Tuto zprávu nelze označit jako nepřečtenou
extension-error-unread-navigation-is-unavailable = Navigace po nepřečtených není dostupná
extension-error-this-action-is-unavailable-with-the-current-permissions = Tato akce není dostupná s aktuálními oprávněními, daty nebo probíhající operací
extension-error-invalid-permission-allow-mask = Neplatná maska povolených oprávnění
extension-error-invalid-permission-deny-mask = Neplatná maska zakázaných oprávnění
extension-error-the-server-has-no-accessible-channel = Server nemá žádný přístupný kanál
extension-error-the-server-has-no-manageable-channel = Server nemá žádný spravovatelný kanál
extension-error-invalid-channel-kind = Neplatný typ kanálu
extension-error-the-server-has-no-channel-where-invites-can = Server nemá žádný kanál, kde lze vytvářet pozvánky
extension-error-invalid-permission-mask = Neplatná maska oprávnění
extension-error-incomplete-role-patch = Neúplná změna role
extension-error-this-action-is-unavailable-with-the-current-permissions-loaded-data-or-pending-operation = Tato akce není dostupná s aktuálními oprávněními, načtenými daty nebo probíhající operací
extension-error-load-this-server-s-settings-before-changing-them = Před změnou nejprve načtěte nastavení tohoto serveru
extension-error-unsupported-app-action = Nepodporovaná akce aplikace
extension-error-background-changes-are-not-granted-for-this-action = Pro tuto akci nejsou změny na pozadí povoleny
extension-error-the-extension-is-no-longer-enabled = Rozšíření už není zapnuté
extension-error-the-account-or-conversation-changed-run-the-extension = Účet nebo konverzace se změnily; spusťte rozšíření znovu.
extension-error-the-watched-stream-changed-run-the-extension-again = Sledovaný stream se změnil; spusťte rozšíření znovu.
extension-error-the-call-changed-run-the-extension-again = Hovor se změnil; spusťte rozšíření znovu.
extension-error-invalid-channel-identifier = Neplatný identifikátor kanálu
extension-error-camera-capture-is-unavailable = Snímání kamery není dostupné
extension-error-no-active-call = Žádný aktivní hovor
extension-error-camera-controls-are-unavailable = Ovládání kamery není dostupné
extension-error-the-external-url-is-invalid = Externí URL je neplatná
extension-error-finish-editing-server-settings-first = Nejdřív dokončete úpravy nastavení serveru
extension-error-search-is-unavailable-while-disconnected = Hledání není bez připojení dostupné
extension-error-pinned-messages-are-unavailable = Připnuté zprávy nejsou dostupné
extension-error-choose-a-conversation-first = Nejdřív vyberte konverzaci
extension-error-threads-are-unavailable-in-this-conversation = Vlákna nejsou v této konverzaci dostupná
extension-error-invalid-user-identifier = Neplatný identifikátor uživatele
extension-error-this-search-is-unavailable-or-invalid = Toto hledání není dostupné nebo je neplatné
extension-error-speaking-is-unavailable-in-this-call = V tomto hovoru nelze mluvit
extension-error-call-controls-are-unavailable = Ovládání hovoru není dostupné
extension-error-this-channel-is-not-readable-in-the-current = Tento kanál nelze v aktuální relaci číst
extension-error-invalid-message-identifier = Neplatný identifikátor zprávy
extension-error-the-voice-call-changed-or-its-controls-are = Hlasový hovor se změnil nebo jeho ovládání není dostupné; spusťte rozšíření znovu.
app-leave-account-title = Opustit tento účet?
app-leave-session-title = Opustit tuto relaci?
app-leave-account-message = Uložené textové koncepty přepnutí přežijí; vybrané soubory je nutné vybrat znovu. Tento účet zůstane v přepínači.
app-leave-session-message = Odhlášení odstraní místní data účtu včetně uložených textových konceptů; vybrané soubory je nutné vybrat znovu.
app-leave-confirm = Zahodit a pokračovat
app-leave-cancel = Pokračovat v práci
app-leave-note-theme-changes = Neuložené změny motivu budou zahozeny.
app-leave-note-forgetting = Počkejte na dokončení odebrání uloženého přihlášení.
app-leave-note-extension-cleanup = Před zavřením se odstraňují data rozšíření.
app-leave-note-cache-cleanup = Čištění historie v mezipaměti čeká; zavřením teď mohou na disku zůstat smazané zprávy.
sign-in-forget-title = Zapomenout { $name }?
sign-in-forget-signed-in-message = Toto je účet, ke kterému jste přihlášeni: budete odhlášeni a jeho uložené přihlášení, historie v mezipaměti a koncepty na tomto zařízení budou odstraněny.
sign-in-forget-message = Jeho uložené přihlášení, historie v mezipaměti a koncepty na tomto zařízení budou odstraněny. Samotný účet Discord zůstane nedotčen; kdykoli se můžete znovu přihlásit.
sign-in-forget-confirm = Zapomenout účet
sign-in-forget-cancel = Ponechat
extension-app-request-public-archives = Načíst veřejná archivovaná vlákna kanálu { $channel }
extension-app-request-private-archives = Načíst soukromá archivovaná vlákna kanálu { $channel }
extension-app-request-joined-private-archives = Načíst soukromá archivovaná vlákna, ke kterým jste se připojili, v kanálu { $channel }
extension-app-open-server-emoji = Otevřít stránku nastavení Emoji serveru { $server }
extension-app-open-server-members = Otevřít stránku nastavení Členové serveru { $server }
extension-app-open-server-roles = Otevřít stránku nastavení Role serveru { $server }
extension-app-open-server-invites = Otevřít stránku nastavení Pozvánky serveru { $server }
extension-app-open-server-audit-log = Otevřít stránku nastavení Protokol auditu serveru { $server }
extension-app-create-text-channel =
    Vytvořit textový kanál na serveru { $server }:
    { $name }
extension-app-create-voice-channel =
    Vytvořit hlasový kanál na serveru { $server }:
    { $name }
extension-app-create-forum-channel =
    Vytvořit kanál fóra na serveru { $server }:
    { $name }
## crates/ui/src/voice.rs (stage)
# Context: stage
stage-live-badge = ŽIVĚ
# Context: stage
stage-no-active-instance = Žádné aktivní téma pódia
# Context: stage
stage-topic-placeholder = O čem toto pódium je?
# Context: stage
stage-start = Spustit pódium
# Context: stage
stage-edit-topic = Upravit téma
# Context: stage
stage-save-topic = Uložit
# Context: stage
stage-end = Ukončit pódium
# Context: stage
stage-confirm-end = Potvrdit ukončení
# Context: stage
stage-cancel = Zrušit
# Context: stage
stage-join = Připojit se k pódiu
# Context: stage
stage-join-hint = Připojte se jako posluchač. Chcete-li mluvit, zvedněte ruku.
# Context: stage
stage-speakers-count = Řečníci · { $count }
# Context: stage
stage-requests-count = Žádosti o slovo · { $count }
# Context: stage
stage-audience-count = Publikum · { $count }
# Context: stage
stage-no-speakers = Na pódiu zatím nejsou žádní řečníci
# Context: stage
stage-no-audience = V publiku zatím nejsou žádní posluchači
# Context: stage
stage-raise-hand = Zvednout ruku
# Context: stage
stage-lower-hand = Sklopit ruku
# Context: stage
stage-speak-on-stage = Mluvit na pódiu
# Context: stage
stage-move-to-audience = Přesunout do publika
# Context: stage
stage-invite-to-speak = Pozvat k mikrofonu
# Context: stage
stage-dismiss-request = Odmítnout
# Context: stage
stage-leave-quietly = Tiše odejít
# Context: stage
stage-requested-badge = Zvednutá ruka
# Context: stage
stage-view-channel = Zobrazit pódium
# Context: stage
stage-invited-badge = Pozván k mluvení
# Context: stage
stage-accept-invite = Přijmout a mluvit
# Context: stage
stage-decline-invite = Odmítnout
# Context: stage
stage-audience-more = +{ $count } dalších

guild-tag-loading = Načítání informací o serveru…
guild-tag-open-server = Otevřít server
guild-tag-retry = Zkusit znovu
guild-tag-online = { $count } online
folder-server-count =
    { $count ->
        [one] { $count } server
        [few] { $count } servery
       *[other] { $count } serverů
    }
guild-tag-members = Členové: { $count }
guild-tag-close = Zavřít informace o serveru
guild-tag-click-hint = Kliknutím zobrazíte informace o serveru
guild-tag-error-unavailable = Informace o serveru nejsou pro tento štítek dostupné.
guild-tag-error-disconnected = Informace o serveru nejsou dostupné bez připojení.
guild-tag-error-invalid = Odpověď s informacemi o serveru je neplatná nebo příliš velká.
guild-tag-error-capacity = Požadavek nebo odpověď s informacemi o serveru překročily bezpečnou kapacitu.
guild-tag-error-forbidden = Přístup odepřen.
guild-tag-error-rate-limited = Překročen limit požadavků. Chvíli počkejte a zkuste to znovu.
guild-tag-error-network = Připojení se nezdařilo.

# Native system tray menu
tray-show = Zobrazit Serein
tray-minimize = Minimalizovat Serein
tray-mute = Ztlumit mikrofon
tray-deafen = Ztlumit zvuk
tray-restart = Restartovat Serein
tray-unread = Nepřečtené zmínky a soukromé zprávy: { $count }
tray-in-voice = V hlasovém kanálu: { $channel }

notification-settings-sound-new-message = Nová zpráva
notification-settings-sound-current-channel = Nová zpráva v právě čteném kanálu
notification-settings-sound-incoming-ring = Příchozí hovor
notification-settings-sound-outgoing-ring = Odchozí hovor
notification-settings-sound-microphone-muted = Ztlumení mikrofonu
notification-settings-sound-microphone-unmuted = Zapnutí mikrofonu
notification-settings-sound-deafen = Ztlumení zvuku a mikrofonu
notification-settings-sound-undeafen = Obnovení zvuku a mikrofonu
notification-settings-sound-camera-on = Zapnutí kamery
notification-settings-sound-screen-share-started = Zahájení sdílení obrazovky
notification-settings-sound-call-joined = Připojení k hovoru
notification-settings-sound-user-left-call = Uživatel opustil hovor
notification-settings-sound-viewer-joined-stream = Divák se připojil ke streamu

# Keyboard shortcut action labels and help
keybinds-action-show-shortcuts = Zobrazit seznam klávesových zkratek
keybinds-action-switch-conversation = Přepnout konverzaci
keybinds-action-search-conversation = Prohledat aktuální konverzaci
keybinds-action-close-overlay = Zavřít nastavení nebo dialog
keybinds-action-navigate-back = Zpět
keybinds-action-navigate-forward = Vpřed
keybinds-action-previous-channel = Předchozí kanál
keybinds-action-next-channel = Další kanál
keybinds-action-previous-unread-channel = Předchozí nepřečtený kanál
keybinds-action-next-unread-channel = Další nepřečtený kanál
keybinds-action-previous-server = Předchozí server
keybinds-action-next-server = Další server
keybinds-action-toggle-server-list = Zobrazit nebo skrýt seznam serverů
keybinds-action-mark-channel-read = Označit kanál jako přečtený
keybinds-action-open-emoji-picker = Otevřít výběr emoji
keybinds-action-open-gif-picker = Otevřít výběr GIFů
keybinds-action-open-sticker-picker = Otevřít výběr samolepek
keybinds-action-insert-new-line = Vložit nový řádek
keybinds-action-edit-last-message = Upravit poslední upravitelnou zprávu
keybinds-action-bold = Tučné písmo
keybinds-action-italic = Kurzíva
keybinds-action-underline = Podtržení
keybinds-action-strikethrough = Přeškrtnutí
keybinds-action-inline-code = Kód v textu
keybinds-action-code-block = Blok kódu
keybinds-action-push-to-mute = Stisknutím ztlumit
keybinds-action-toggle-mute = Přepnout ztlumení mikrofonu
keybinds-action-toggle-deafen = Přepnout ztlumení zvuku a mikrofonu
keybinds-action-copy-issue-diagnostics = Zkopírovat diagnostické údaje
keybinds-section-navigation-description = Pohybujte se v Serein bez myši.
keybinds-section-chat = Chat
keybinds-section-chat-description = Provádějte akce v otevřené konverzaci.
keybinds-section-messages-description = Zkratky editoru fungují jen při psaní.
keybinds-section-formatting-description = Použijte nebo odstraňte formátování v editoru.
keybinds-section-development-description = Zkopírujte informace o sestavení a prostředí pro hlášení problému.
keybinds-section-voice-description = Ovládejte mikrofon a příchozí zvuk během hovoru.
keybinds-release-delay = Prodleva po uvolnění tlačítka hovoru
keybinds-release-delay-description = Po uvolnění klávesy ještě krátce vysílejte, aby se neodřízl konec slova.
keybinds-conflict = Již přiřazeno k akci { $name }.
keybinds-status-no-global-voice = Žádné hlasové zkratky nejsou nastaveny globálně. Fungují, když je Serein aktivní.

# Runtime settings localization
messaging-permissions-spam-all = Filtrovat veškerý spam
messaging-permissions-spam-non-friends = Filtrovat zprávy od lidí mimo přátele
messaging-permissions-spam-recommended = Doporučeno
messaging-permissions-spam-off = Nefiltrovat spam
messaging-permissions-allow-other-member-dms = Povolit soukromé zprávy od ostatních členů serveru
messaging-permissions-filter-unknown-members = Filtrovat zprávy od neznámých členů serveru
messaging-permissions-filter-unknown-members-description = Přesouvat zprávy od neznámých lidí do žádostí o zprávy.
messaging-permissions-friend-everyone = Všichni
messaging-permissions-friend-friends-of-friends = Přátelé přátel
messaging-permissions-friend-server-members-description = Pouze ze serverů, kde povolujete soukromé zprávy.
messaging-permissions-personalized-messages = Zobrazovat personalizované zprávy
messaging-permissions-personalized-messages-description = Zobrazovat personalizované zprávy v žádostech o přátelství. Po přijetí zpráva zůstane v soukromých zprávách.
messaging-permissions-game-friend-dms-description = Přátelé z propojených her mohou posílat soukromé zprávy a pozvánky ke hře, i když hra neběží.
messaging-permissions-game-dms-same-game = Zobrazovat jen zprávy od lidí, kteří také hrají tuto hru
messaging-permissions-game-dms-off = Nezobrazovat soukromé zprávy
voice-settings-stop-preview = Zastavit náhled
voice-settings-preview-camera = Náhled kamery
voice-settings-profile-isolation = Izolace hlasu
voice-settings-profile-isolation-description = Automatické potlačení šumu, ozvěny a automatické zesílení řeči.
voice-settings-profile-studio = Studio
voice-settings-profile-studio-description = Otevřený mikrofon bez potlačení šumu, ozvěny a automatického zesílení.
voice-settings-profile-custom = Vlastní
voice-settings-profile-custom-description = Vyberte potlačení šumu, citlivost a zpracování.
voice-settings-suppression-fallback = RNNoise je aktivní: zařízení je příliš vytížené pro DeepFilterNet.
voice-settings-input-level = Úroveň vstupu: { $level } dBFS
voice-settings-suppression-auto-description = Používá DeepFilterNet, při vysoké zátěži RNNoise.
voice-settings-suppression-moderate = Střední
voice-settings-suppression-very-high = Velmi vysoká
voice-settings-microphone-quality = Kvalita mikrofonu
voice-settings-microphone-quality-description = Zvuk mikrofonu, který ostatní slyší při hovoru. Platí ihned.
voice-settings-quality-channel = Standard Discordu
voice-settings-quality-channel-description = Datový tok kanálu (64 kb/s, pokud jej server nezvýšil) s obnovou ztracených paketů. Jako Discord; vhodné pro Wi-Fi a mobilní sítě.
voice-settings-quality-maximum = Maximální
voice-settings-quality-maximum-description = Stereo 510 kb/s, při hovoru přenos asi 0,5 Mb/s, bez obnovy ztrát. Pro hudbu a nástroje při stabilním kabelovém připojení.
voice-camera-preview-blocked = Náhled je během hovoru vypnutý. Zapněte kameru během hovoru, aby se zde zobrazila.
voice-camera-settings-changed = Nastavení kamery se změnilo. Klikněte na Náhled kamery.
voice-camera-opening = Otevírání kamery…
voice-camera-local-preview = Místní náhled kamery · nesdílený
voice-camera-looking = Hledání kamer…
voice-camera-discovery-start-failed = Nepodařilo se zahájit hledání kamer
voice-camera-not-found = Nenalezeny žádné kamery. Zkontrolujte připojení nebo instalaci virtuální kamery a obnovte seznam.
voice-camera-loaded = Kamery načteny
voice-camera-discovery-stopped = Hledání kamer bylo zastaveno
voice-camera-discovery-failed = Hledání kamer selhalo
keybinds-status-ready = Globální hlasové zkratky jsou povoleny.
keybinds-status-disabled = Globální zkratky jsou vypnuty. Fungují, když je Serein aktivní.
keybinds-status-wayland-pending = Schvalte globální hlasové zkratky v dialogu prostředí.
keybinds-status-wayland-unavailable = Globální zkratky byly zamítnuty nebo portál GlobalShortcuts není dostupný; fungují v aktivním Serein.
keybinds-status-unavailable = Globální hlasové zkratky nejsou v systému dostupné; fungují v aktivním Serein.
keybinds-status-invalid = Některé zkratky nelze globálně zaregistrovat; fungují v aktivním Serein.
keybinds-status-modifier-required = Přidejte Ctrl, Alt, Shift nebo Command pro globální zkratku; funguje v aktivním Serein.
keybinds-status-input-monitoring = Povolte Serein v Nastavení systému > Soukromí a zabezpečení > Monitorování vstupu pro zkratky jedné klávesy v jiných aplikacích.
extensions-ui-add-tool = Přidejte nový nástroj do svých konverzací.
extensions-ui-description-anonymise-file-names = Připojeným souborům přidělí náhodný název, aby se původní název neodeslal. Dostupné na všech platformách.
extensions-ui-description-clear-urls = Automaticky odstraňuje sledovací prvky z odesílaných adres URL. Dostupné na všech platformách.
extensions-ui-description-copy-emoji-markdown = Kopírujte emoji z výběru a reakcí jako formátovaný text, např. <:blobcatcozy:1026533070955872337>.
extensions-ui-description-reverse-image-search = Vyhledejte obrázek v Google Lens, Bing, Yandex, TinEye nebo SauceNAO z kontextové nabídky.
extensions-ui-description-message-delete-protector = Po odstranění zobrazí dříve viděné zprávy této relace červeně. Vymažou se po vypnutí nebo odhlášení.
voice-settings-suppression-low = Nízká
voice-settings-suppression-high = Vysoká

## Theme editor runtime labels

theme-editor-runtime-save-name = Před uložením zadejte název motivu a autora.
theme-editor-runtime-save-license = Před uložením zadejte licenci a verzi.
theme-editor-runtime-save-manifest = Zkontrolujte licenci, verzi a volitelnou URL zdroje.
theme-editor-runtime-save-color = Opravte zvýrazněnou hodnotu barvy.
theme-editor-runtime-save-opacity = Krytí obrázku a sekcí nastavte mezi 0% a 100%.
theme-editor-runtime-save-gradient = Opravte zvýrazněnou hodnotu přechodu.
theme-editor-runtime-save-settings = Před uložením zkontrolujte zbývající nastavení motivu.
theme-editor-runtime-placeholder-name = Můj motiv
theme-editor-runtime-placeholder-author = Vaše jméno
theme-editor-runtime-image-fit = Přizpůsobení obrázku
theme-editor-runtime-start-color = Počáteční barva
theme-editor-runtime-end-color = Koncová barva
theme-editor-runtime-body-text = Hlavní text
theme-editor-runtime-headings = Nadpisy
theme-editor-runtime-buttons = Tlačítka
theme-editor-runtime-icons = Ikony
theme-editor-runtime-small-text = Malý text
theme-editor-runtime-code = Kód
theme-editor-runtime-control-height = Výška ovládacích prvků
theme-editor-runtime-item-spacing = Mezery mezi prvky
theme-editor-runtime-button-padding = Vnitřní okraje tlačítek
theme-editor-runtime-control-corners = Rohy ovládacích prvků
theme-editor-runtime-window-corners = Rohy okna
theme-editor-runtime-menu-corners = Rohy nabídky
theme-editor-runtime-discard-title = Zahodit neuložený motiv?
theme-editor-runtime-discard-description = Změny nebyly uloženy.
theme-editor-runtime-top = Nahoře
theme-editor-runtime-header = Záhlaví
theme-editor-runtime-window-background = Pozadí okna
theme-editor-runtime-sidebar = Postranní panel
theme-editor-runtime-message-area = Oblast zpráv
theme-editor-runtime-cards = Karty a vstup zpráv
theme-editor-runtime-hover = Najetí myší
theme-editor-runtime-selection = Výběr
theme-editor-runtime-borders = Okraje
theme-editor-runtime-secondary-text = Vedlejší text
theme-editor-runtime-accent-text = Text na akcentu
theme-editor-runtime-success = Úspěch
theme-editor-runtime-warning = Varování
theme-editor-runtime-danger = Chyba a nebezpečí
theme-editor-runtime-mention-background = Pozadí zmínky
theme-editor-runtime-mention-text = Text zmínky
theme-editor-runtime-accent-description = Tlačítka, výběr a zvýraznění
theme-editor-runtime-text-description = Zprávy a běžné popisky
theme-editor-runtime-muted-description = Časové údaje a pomocný text
theme-editor-runtime-sidebar-description = Seznamy kanálů, konverzací a členů
theme-editor-runtime-message-description = Pozadí za vašimi zprávami
theme-editor-runtime-horizontal = Vodorovně
theme-editor-runtime-vertical = Svisle

## Rich presence runtime labels

rich-presence-runtime-profile-preview = NÁHLED PROFILU
rich-presence-runtime-artwork-placeholder = Obrázky se načtou po použití. Náhled konceptu používá zástupné obrázky.
rich-presence-runtime-empty-title = Zde se zobrazí vaše aktivita
rich-presence-runtime-empty-description = Zadejte ID aplikace a název aktivity a vyberte Náhled.
rich-presence-runtime-sharing-off = Sdílení aktivity je vypnuté. Zapněte je v Nastavení > Registrované hry, aby se aktivita zveřejnila.
rich-presence-runtime-demo = Offline ukázka. Nic se nezveřejňuje.
rich-presence-runtime-offline = Offline. Uložená aktivita čeká na připojení.
rich-presence-runtime-sharing-hint = Zapněte sdílení aktivity v Nastavení > Registrované hry. Neviditelný stav aktivitu skryje.
rich-presence-runtime-party = Skupina: { $current } / { $max }
rich-presence-runtime-timer-elapsed = Čas od začátku; použití změn zachová časovač.
rich-presence-runtime-timer-local-day = Časovač začíná o místní půlnoci.

## Local storage progress

settings-storage-status-loading-appearance = Načítání místního vzhledu…
settings-storage-status-saving = Ukládání místních změn…
settings-storage-status-saved = Místní změny uloženy
settings-storage-status-waiting-clear = Čekání na vymazání historie z mezipaměti; mezipaměť historie je dočasně vypnutá
settings-storage-status-cleared = Historie z mezipaměti byla vymazána; uložené koncepty zůstaly zachovány
settings-storage-status-cleared-disabled = Požadované vymazání historie dokončeno; po chybě úložiště zůstane mezipaměť historie vypnutá až do restartu
settings-storage-status-drafts-restored = Uložené koncepty obnoveny; před opětovným odesláním obnoveného textu zkontrolujte konverzaci

slash-commands-permission-channel = Na tomto kanálu nemáte oprávnění použít tento příkaz.
slash-commands-unavailable-here = V této konverzaci nejsou příkazy aplikací dostupné
slash-commands-finish-interaction = Nejdřív dokončete probíhající interakci s aplikací
slash-commands-refresh-first = Nejdřív obnovte seznam příkazů aplikací
slash-commands-no-longer-available = Tento příkaz už není dostupný
slash-commands-permission-here = Zde nemáte oprávnění použít tento příkaz
slash-commands-enter-channel-id = Zadejte identifikátor kanálu
slash-commands-accessible-channel = Vyberte kanál požadovaného typu, ke kterému máte přístup
slash-commands-start-failed = Nepodařilo se zahájit interakci s aplikací

voice-join-already-here = Tohoto hovoru se již účastníte.
voice-join-permissions = Podle aktuálních údajů o oprávněních se k tomuto kanálu nelze připojit.
voice-join-preview = V offline náhledu nejsou hovory dostupné. Mikrofon se nepoužívá.
voice-join-session = V této relaci nejsou hlasové hovory dostupné.
voice-join-reconnect = Před voláním se znovu připojte k Discordu.
voice-join-wait = Čeká se na odpojení předchozího hovoru.
voice-join-limit = Tento hovor má příliš mnoho účastníků
voice-join-full = Tento hlasový kanál je plný
voice-join-unavailable = K tomuto hovoru se už nelze připojit
voice-join-another = Už se účastníte jiného hovoru

sign-in-status-connecting = Připojování k Discordu…
sign-in-status-reconnecting = Opětovné připojování k Discordu…
sign-in-status-waiting = Čeká se na přihlášení k Discordu
sign-in-status-crashed = Přihlašovací okno se nečekaně zavřelo. Zkuste to znovu.
sign-in-status-incomplete = Přihlášení nebylo dokončeno. Zkuste to znovu.
sign-in-status-expired = Platnost relace vypršela. Přihlaste se znovu.
sign-in-status-challenged = Discord vyžaduje bezpečnostní kontrolu, kterou Serein nedokáže provést. Dokončete ji v oficiální aplikaci.
sign-in-status-forbidden = Přístup odepřen
sign-in-status-restricted = Váš účet Discord vyžaduje pozornost. Zkontrolujte ho v oficiální aplikaci.
sign-in-status-blocked = Discord tento požadavek zablokoval. Podívejte se do oficiální aplikace.
sign-in-status-network = Připojení se nezdařilo
sign-in-status-ambiguous = Výsledek operace se nepodařilo ověřit. Před dalším pokusem ho zkontrolujte v oficiální aplikaci.
sign-in-status-protocol = Discord odeslal odpověď, kterou Serein nedokáže přečíst.
sign-in-status-capacity = Příliš mnoho dat pro bezpečné zpracování. Připojení bylo ukončeno.
sign-in-status-invalid = Tato uživatelská relace není platná.
sign-in-status-removing = Odebírání uložených přihlašovacích údajů…
sign-in-status-store-unreachable = Úložiště přihlašovacích údajů není dostupné. Údaje mohly zůstat uložené.
sign-in-status-reading = Načítání uložených přihlašovacích údajů tohoto účtu…
sign-in-status-read-failed = Uložené přihlašovací údaje se nepodařilo načíst. Přihlaste se znovu.
sign-in-status-account-removed = Uložený účet byl z tohoto zařízení odebrán
sign-in-status-missing = Pro tento účet nejsou uložené přihlašovací údaje. Obnovte je opětovným přihlášením.
sign-in-status-switch-failed = Účet se nepodařilo uložit pro přepínání účtů. Zkuste se znovu přihlásit.
sign-in-status-stored = Přihlašovací údaje byly uloženy do systémového úložiště
sign-in-status-file = Systémová klíčenka nebyla nalezena. Přihlašovací údaje jsou uloženy v soukromém souboru v datové složce aplikace Serein.
sign-in-status-save-failed = Přihlašovací údaje se nepodařilo uložit. Příště se budete muset znovu přihlásit.
sign-in-status-removed = Uložené přihlašovací údaje byly odebrány
sign-in-status-remove-failed = Uložené přihlašovací údaje se nepodařilo odebrat ze systémového úložiště.
sign-in-status-saved-invalid = Uložené přihlašovací údaje už neplatí. Přihlaste se znovu.
sign-in-status-store-timeout = Úložiště přihlašovacích údajů neodpovědělo. Přihlaste se znovu.

# Server settings: tag, boosts, access, moderation, community and template pages
server-tools-cancel = Zrušit
server-tools-loading = Načítání…
server-tools-reload = Zkusit znovu
server-settings-app-directory = Adresář aplikací

server-profile-visibility = Viditelnost
server-profile-private = Soukromý profil
server-profile-private-detail = Obsah profilu vidí jen členové serveru. Všichni ostatní k jeho zobrazení potřebují pozvánku.

server-tag-title = Štítek serveru
server-tag-subtitle = Vytvořte štítek, který si členové mohou dát vedle jména a reprezentovat tak tento server.
server-tag-locked = Štítky serveru se odemykají boosty. Kolik jich tento server potřebuje, určuje Discord.
server-tag-name = Štítek
server-tag-name-detail = Dvě až čtyři písmena nebo číslice.
server-tag-reapply = Po změně štítku si ho musí každý člen nasadit znovu.
server-tag-badge = Odznak
server-tag-badge-detail = Když se změní jen odznak, štítek členům zůstane. Discord kreslí vlastní grafiku; toto jsou náhradní symboly.
server-tag-badge-sword = Meč
server-tag-badge-water-drop = Kapka vody
server-tag-badge-skull = Lebka
server-tag-badge-toadstool = Muchomůrka
server-tag-badge-moon = Měsíc
server-tag-badge-lightning = Blesk
server-tag-badge-leaf = List
server-tag-badge-heart = Srdce
server-tag-badge-fire = Oheň
server-tag-badge-compass = Kompas
server-tag-badge-crosshairs = Zaměřovač
server-tag-badge-flower = Květina
server-tag-badge-force = Síla
server-tag-badge-gem = Drahokam
server-tag-badge-lava = Láva
server-tag-badge-psychic = Psychická síla
server-tag-badge-smoke = Kouř
server-tag-badge-snow = Sníh
server-tag-badge-sound = Zvuk
server-tag-badge-sun = Slunce
server-tag-badge-wind = Vítr
server-tag-colors = Barva odznaku
server-tag-color-primary = Primární barva
server-tag-color-secondary = Sekundární barva
server-tag-preview = Náhled
server-tag-preview-message = Takto vypadá štítek v chatu.
server-tag-private = Profil tohoto serveru je soukromý, takže lidé mimo server po kliknutí na štítek jeho podrobnosti neuvidí.

server-boost-title = Výhody boostů
server-boost-subtitle = Nastavte výhody, které členové odemknou boostováním tohoto serveru.
server-boost-count = { $count ->
    [one] { $count } boost
    [few] { $count } boosty
   *[other] { $count } boostů
}
server-boost-level = Úroveň { $level }
server-boost-level-none = Žádná úroveň
server-boost-have = { $have } z { $need } boostů
server-boost-needs-one = Odemkne se na úrovni 1
server-boost-needs-two = Odemkne se na úrovni 2
server-boost-needs-three = Odemkne se na úrovni 3
server-boost-progress = Zobrazit ukazatel postupu boostů
server-boost-progress-detail = Ukazatel se zobrazuje pod názvem serveru v seznamu kanálů.
server-boost-banner-picker-title = Vyberte banner serveru
server-boost-splash-picker-title = Vyberte pozadí pozvánky
server-boost-banner = Pozadí banneru serveru
server-boost-banner-detail = Zobrazuje se nahoře v seznamu kanálů.
server-boost-banner-size = Alespoň 960×540 v poměru 16:9. PNG nebo JPEG.
server-boost-splash = Pozadí pozvánky na server
server-boost-splash-detail = Zobrazí se, když někdo otevře odkaz s pozvánkou na tento server.
server-boost-splash-size = Alespoň 1920×1080 v poměru 16:9. PNG nebo JPEG.
server-boost-choose = Nahrát pozadí
server-boost-remove = Odebrat
server-boost-error-size = Tento obrázek je příliš velký. Vyberte menší.
server-boost-vanity = Vlastní odkaz na pozvánku
server-boost-vanity-detail = Dejte serveru adresu, která se snadno pamatuje. Připojit se může kdokoli s odkazem, proto vyberte kanál, který smí vidět všichni.
server-boost-vanity-save = Nastavit odkaz

server-soundboard-title = Soundboard
server-soundboard-subtitle = Nahrajte zvukové reakce, které může kdokoli na tomto serveru přehrát v hlasových kanálech.
server-soundboard-upload = Nahrát zvuk
server-soundboard-picker-title = Vyberte zvuk
server-soundboard-sounds = Zvuky
server-soundboard-slots = Volné sloty: { $free } z { $total }
server-soundboard-empty = Žádné zvuky
server-soundboard-empty-detail = Nahrajte zvuk a rozjeďte zábavu.
server-soundboard-play = Přehrát zvuk
server-soundboard-stop = Zastavit zvuk
server-soundboard-by = Nahráno uživatelem { $name } · { $volume }
server-soundboard-edit = Upravit zvuk
server-soundboard-delete = Smazat zvuk
server-soundboard-delete-message = Smazat „{ $name }“ všem na tomto serveru? Tuto akci nelze vrátit.
server-soundboard-name = Emoji a název
server-soundboard-name-detail = 2 až 32 znaků. Emoji je nepovinné.
server-soundboard-volume = Hlasitost
server-soundboard-save = Uložit zvuk
server-soundboard-error-size = Zvuky mohou mít nejvýše 512 KB a 5,2 sekundy.
server-soundboard-error-format = Vyberte soubor MP3 nebo OGG.

server-access-title = Přístup
server-access-subtitle = Určete, jak se lidé na tento server dostanou a s čím musí nejdřív souhlasit.
server-access-join = Jak se lidé mohou připojit?
server-access-join-detail = Platí pouze pro nové členy.
server-access-invite = Jen na pozvání
server-access-invite-detail = Lidé se mohou připojit pomocí pozvánky.
server-access-apply = Žádost o vstup
server-access-apply-detail = Lidé pošlou žádost, kterou schvalují moderátoři.
server-access-discoverable = Objevitelný
server-access-discoverable-detail = Kdokoli může server najít v Objevování a připojit se.
server-access-discoverable-note = Objevování vyžaduje komunitní server, který splňuje požadavky Discordu. Změňte to v Discordu.
server-access-age = Server s věkovým omezením
server-access-age-detail = Lidé musí potvrdit, že jsou dost staří na zobrazení tohoto serveru. Nezletilí členové ho neotevřou.
server-access-rules = Pravidla serveru
server-access-rules-detail = Noví členové musí před psaním a reagováním souhlasit s pravidly.
server-access-enter-rule = Napište pravidlo
server-access-add-rule = Přidat pravidlo
server-access-remove-rule = Odebrat pravidlo
server-access-needs-rule = Každé pravidlo musí mít text a je potřeba alespoň jedno.
server-access-examples = Příklady pravidel
server-access-example-civil = Buďte slušní a ohleduplní
server-access-example-civil-text = Chovejte se ke všem s respektem. Obtěžování, hony na čarodějnice, sexismus, rasismus a nenávistné projevy se netolerují.
server-access-example-spam = Žádný spam ani vlastní propagace
server-access-example-spam-text = Žádný spam ani vlastní propagace, například pozvánky na servery a reklamy, bez povolení týmu serveru. To platí i pro přímé zprávy ostatním členům.
server-access-example-nsfw = Žádný věkově omezený ani obscénní obsah
server-access-example-nsfw-text = Žádný věkově omezený ani obscénní obsah. Týká se textu, obrázků a odkazů s nahotou, sexem, extrémním násilím nebo jiným znepokojivým materiálem.
server-access-example-safe = Pomozte udržet bezpečí
server-access-example-safe-text = Pokud uvidíte něco proti pravidlům nebo něco, kvůli čemu se necítíte bezpečně, řekněte to týmu serveru. Chceme, aby tu byl každý vítán.

server-safety-moderators = Moderátoři a členové
server-safety-mfa = Vyžadovat od moderátorů dvoufázové ověření
server-safety-mfa-detail = Moderátoři ho potřebují k vyhazování, banování a oddechovým časům členů a k mazání zpráv. Nejdřív ho zapněte na svém účtu.
server-safety-mfa-owner = Toto může změnit jen vlastník serveru.
server-safety-prune = Členy mohou pročišťovat jen správci
server-safety-prune-detail = Jinak může neaktivní členy odebrat kdokoli, kdo smí vyhazovat členy a spravovat server.
server-safety-members = Zobrazit Členy v seznamu kanálů
server-safety-members-detail = Moderátoři uvidí nad kanály stránku Členové.
server-safety-members-community = Na komunitních serverech vždy zapnuto.
server-safety-alerts = Upozornění na aktivitu
server-safety-alerts-detail = Dostávejte upozornění, když Discord na tomto serveru zaznamená neobvyklou aktivitu.
server-safety-channel = Kanál pro bezpečnostní oznámení
server-safety-channel-detail = Discord sem posílá bezpečnostní upozornění o tomto serveru. Vyberte soukromý kanál.
server-safety-channel-none = Žádný kanál
server-safety-activity = Upozorňovat na neobvyklou aktivitu
server-safety-activity-detail = Discord hlídá nájezdy na server a vlny nevyžádaných přímých zpráv.
server-safety-activity-needs-channel = Nejdřív vyberte kanál pro bezpečnostní oznámení.

server-bans-title = Bany
server-bans-subtitle = Ban platí pro účet a jeho IP adresu. Ban na IP lze obejít přes proxy, ověření telefonem to ale velmi ztěžuje.
server-bans-search = Hledat
server-bans-search-hint = Hledat podle ID uživatele nebo uživatelského jména
server-bans-no-reason = Důvod neuveden
server-bans-revoke = Zrušit ban
server-bans-revoke-title = Zrušit tento ban?
server-bans-revoke-message = Uživatel { $name } se bude moci znovu připojit k serveru.
server-bans-more = Zobrazit další
server-bans-empty = Žádné bany
server-bans-empty-detail = Zatím jste nikoho nezabanovali. Pokud to někdy bude potřeba, neváhejte.
server-bans-no-match = Žádné odpovídající bany
server-bans-no-match-detail = Zkuste celé uživatelské jméno nebo ID uživatele.

server-automod-title = AutoMod
server-automod-subtitle = Nechte Discord zachytit nechtěné zprávy dřív, než je někdo uvidí.
server-automod-set-up = Nastavit
server-automod-create = Vytvořit
server-automod-edit = Upravit pravidlo
server-automod-delete = Smazat pravidlo
server-automod-delete-message = Smazat pravidlo „{ $name }“? AutoMod ho okamžitě přestane uplatňovat.
server-automod-other = Ostatní pravidla
server-automod-foreign = Toto pravidlo upravte v Discordu.
server-automod-kind-mentions = Blokovat spam zmínkami
server-automod-kind-mentions-detail = Zastaví zprávy, které zmiňují příliš mnoho rolí a uživatelů.
server-automod-kind-spam = Blokovat podezřelý spam
server-automod-kind-spam-detail = Zastaví text, který rozpozná spamový filtr Discordu.
server-automod-kind-presets = Blokovat často nahlašovaná slova
server-automod-kind-presets-detail = Použijte vlastní seznamy Discordu s vulgarismy, urážkami a sexuálním obsahem.
server-automod-kind-words = Blokovat vlastní slova
server-automod-kind-words-detail = Vytvořte až šest filtrů s vlastními slovy a vzory.
server-automod-kind-profile = Blokovat slova ve jménech profilů
server-automod-kind-profile-detail = Pozastaví členy, jejichž uživatelské jméno nebo přezdívka obsahuje vaše slova.
server-automod-response-block = Blokovat zprávu
server-automod-response-alert = Poslat upozornění
server-automod-response-timeout = Dát oddechový čas
server-automod-response-quarantine = Blokovat interakce
server-automod-enabled = Pravidlo je aktivní
server-automod-name = Název pravidla
server-automod-words = Zvolte slova
server-automod-keywords = Slova a fráze
server-automod-keywords-detail = Oddělujte je čárkami nebo novými řádky. Pro částečnou shodu použijte *: koč* najde kočár, *koč najde skoč.
server-automod-patterns = Vzory Regex
server-automod-patterns-detail = Pokročilé: jeden vzor ve stylu Rustu na řádek.
server-automod-allowed = Povolená slova
server-automod-allowed-detail = Výjimky, které toto pravidlo nikdy nespustí.
server-automod-language = Vyberte, co blokovat
server-automod-preset-profanity = Hrubé vulgarismy
server-automod-preset-profanity-detail = Nadávky a sprostá slova.
server-automod-preset-slurs = Urážky a hanlivé výrazy
server-automod-preset-slurs-detail = Osobní urážky a slova, která mohou být nenávistným projevem.
server-automod-preset-sexual = Sexuální obsah
server-automod-preset-sexual-detail = Sexuálně explicitní slova a chování.
server-automod-limits = Nastavte limit
server-automod-mentions = Jedinečné zmínky na zprávu
server-automod-mentions-detail = Zachytí zprávy s větším počtem zmínek rolí a uživatelů.
server-automod-raid = Ochrana před nájezdy zmínek
server-automod-raid-detail = Zachytí náhlé vlny zmínek a na chvíli je pozastaví.
server-automod-response = Zvolte reakci
server-automod-block = Zablokovat zprávu
server-automod-block-detail = Zpráva se nikdy neodešle a člen se dozví proč.
server-automod-block-message = Vlastní vysvětlení pro člena (nepovinné)
server-automod-quarantine = Blokovat interakce člena
server-automod-quarantine-detail = Člen nemůže psát, reagovat ani se připojit k hlasu, dokud si nezmění jméno.
server-automod-alert = Poslat upozornění
server-automod-alert-detail = Moderátoři v tomto kanálu uvidí zprávu i jejího odesílatele.
server-automod-alert-none = Bez upozornění
server-automod-timeout = Dát členovi oddechový čas
server-automod-timeout-detail = Po tuto dobu nemůže psát ani reagovat.
server-automod-timeout-permission = K použití potřebujete oprávnění udělovat členům timeout.
server-automod-timeout-none = Bez oddechového času
server-automod-time-minute = 1 minuta
server-automod-time-five-minutes = 5 minut
server-automod-time-ten-minutes = 10 minut
server-automod-time-hour = 1 hodina
server-automod-time-day = 1 den
server-automod-time-week = 1 týden
server-automod-exempt = Povolit výjimky
server-automod-exempt-detail = Členové, kteří mohou spravovat server, mají vždy výjimku.
server-automod-exempt-roles = Vyjmuté role
server-automod-exempt-channels = Vyjmuté kanály
server-automod-exempt-add = Přidat…
server-automod-exempt-remove = Odebrat tuto výjimku
server-automod-incomplete = Zadejte název pravidla, co má zachytávat, a alespoň jednu reakci.
server-automod-save = Uložit pravidlo

server-widget-title = Widget serveru
server-widget-subtitle = Ukažte na svém webu, kdo je online. Kdo vidí widget, může zobrazit i profil serveru.
server-widget-enable = Povolit widget serveru
server-widget-enable-detail = Změny widgetu se projeví okamžitě.
server-widget-channel = Kanál pozvánky
server-widget-channel-detail = Sem vede tlačítko pro připojení ve widgetu.
server-widget-no-invite = Bez pozvánky
server-widget-json = JSON API

server-community-title = Komunita
server-community-subtitle = Spravujte kanály a jazyk, které Discord pro tento komunitní server používá.
server-community-enable = Zapnout Komunitu
server-community-enable-title = Je tento server komunita?
server-community-enable-subtitle = Udělejte z něj komunitní server a získejte další nástroje pro moderování a růst.
server-community-grow = Rozšiřte svou komunitu
server-community-grow-detail = Přihlaste se do Objevování, ať vás najdou noví lidé, a sledujte, jak si server vede.
server-community-engage = Udržte členy v obraze
server-community-engage-detail = Vítejte lidi pomocí onboardingu a pište do oznamovacích kanálů a fór.
server-community-updates = Zůstaňte informováni
server-community-updates-detail = Discord posílá moderátorům komunit novinky o funkcích.
server-community-setup = Nastavte základy
server-community-setup-detail = Komunitní servery potřebují místo pro pravidla a místo pro aktualizace od Discordu.
server-community-rules-channel = Kanál s pravidly nebo zásadami
server-community-rules-channel-detail = Zde si členové přečtou pravidla serveru.
server-community-updates-channel = Kanál pro aktualizace komunity
server-community-updates-channel-detail = Discord sem posílá oznámení pro moderátory. Nejlepší je soukromý kanál týmu.
server-community-create-channel = Vytvořit za mě
server-community-changes = Co se změní
server-community-changes-detail = Discord tato nastavení vyžaduje, aby větší servery zůstaly bezpečné.
server-community-change-verification = Členové potřebují před psaním ověřený e-mail.
server-community-change-filter = Média od všech členů se kontrolují na explicitní obsah.
server-community-change-notifications = Výchozí oznámení se přepnou jen na zmínky.
server-community-review-everyone = Zkontrolujte také roli @everyone v sekci Role a odeberte jí moderátorská oprávnění.
server-community-agree = Souhlasím a rozumím
server-community-agree-detail = Server musí dodržovat Zásady komunity Discordu, které se mohou časem měnit.
server-community-guidelines = Přečíst Zásady komunity
server-community-save-to-finish = Uložením změn dokončíte přeměnu na komunitní server.
server-community-language = Hlavní jazyk
server-community-language-detail = Používá se v Objevování a ve zprávách, které Discord posílá na tento server.
server-community-disable = Vypnout Komunitu
server-community-disable-detail = Oznamovací kanály, onboarding a další funkce Komunity přestanou fungovat.
server-community-disabling-note = Uložením změn Komunitu vypnete, resetováním ji zachováte.

server-template-title = Šablona serveru
server-template-subtitle = Sdílejte odkaz, přes který si kdokoli vytvoří nový server se stejnou strukturou.
server-template-copies = Šablona zkopíruje
server-template-copies-channels = Kanály a témata kanálů
server-template-copies-roles = Role a oprávnění
server-template-copies-settings = Výchozí nastavení serveru
server-template-skips = Šablona nezkopíruje
server-template-skips-messages = Zprávy ani jiný obsah
server-template-skips-members = Členy ani boty
server-template-skips-perks = Ikonu serveru, boosty ani jiné výhody
server-template-name = Název šablony
server-template-name-hint = Například: Školní klub nebo Komunita umělců
server-template-description = Popis šablony
server-template-description-hint = K čemu budou lidé tento server používat?
server-template-generate = Vygenerovat šablonu
server-template-save = Uložit šablonu
server-template-link = Odkaz na šablonu
server-template-uses = { $count ->
    [one] Použito { $count }krát
    [few] Použito { $count }krát
   *[other] Použito { $count }krát
}
server-template-copy = Kopírovat
server-template-copied = Zkopírováno
server-template-sync = Synchronizovat se serverem
server-template-dirty = Server se od poslední synchronizace šablony změnil.
server-template-synced = Šablona odpovídá serveru.
server-template-sync-action = Synchronizovat šablonu
server-template-delete = Smazat šablonu
server-template-delete-message = Odkaz přestane všem fungovat. Tuto akci nelze vrátit.

# Server Guide, Channels & Roles and onboarding pages
server-guide-title = Průvodce serverem
server-guide-get-started = Začínáme
server-guide-progress = { $done } z { $total }
server-guide-read-rules = Přečíst si pravidla
server-guide-resources = Materiály
server-guide-invite = Pozvat
server-guide-established = Založeno { $date }
server-guide-empty = Tento server ještě nemá nastaveného průvodce.
channels-roles-title = Kanály a role
channels-roles-customize = Přizpůsobit
channels-roles-questions = Otázky k přizpůsobení
channels-roles-questions-hint = Odpověz na otázky a získej přístup k dalším kanálům a rolím.
channels-roles-new-options = Nové možnosti
channels-roles-new = Nové
channels-roles-choose-all = Vyber vše, co se hodí.
channels-roles-none = Tento server nemá žádné otázky k zodpovězení.
channels-roles-tip-title = Vyber si své kanály
channels-roles-tip-body = Uprav si seznam kanálů tak, aby v něm bylo jen to, co tě zajímá.
channels-roles-active = Aktivita { $ago }
channels-roles-no-match = Hledání neodpovídá žádný kanál.
onboarding-step = Otázka { $current } z { $total }
onboarding-required = Povinné
onboarding-back = Zpět
onboarding-next = Další
onboarding-skip = Přeskočit
onboarding-common = Společné s dalšími lidmi: { $count }
onboarding-roles = Získáš role: { $roles }.
onboarding-list-and = { $first } a { $last }
onboarding-last-step = Poslední krok
onboarding-read-rules = Přečti si pravidla serveru a odsouhlas je
onboarding-agree-note = Kliknutím na „{ $button }“ potvrzuješ, že sis pravidla serveru přečetl(a) a souhlasíš s nimi.
server-members-applying = Měním členy: { $done } z { $total }
server-members-ban = Zabanovat členy
server-members-ban-detail = Nemohou se znovu připojit, dokud ban nezrušíte.
server-members-ban-title =
    { $count ->
        [one] Zabanovat { $count } člena?
        [few] Zabanovat { $count } členy?
       *[other] Zabanovat { $count } členů?
    }
server-members-clear-selection = Zrušit výběr
server-members-copy-ids = Kopírovat ID uživatelů
server-members-edit-roles = Upravit role
server-members-filter-by = Filtrovat podle: { $column }
server-members-kick = Vyhodit členy
server-members-kick-title =
    { $count ->
        [one] Vyhodit { $count } člena?
        [few] Vyhodit { $count } členy?
       *[other] Vyhodit { $count } členů?
    }
server-members-of-total =
    { $count ->
        [one] z { $count } člena
        [few] ze { $count } členů
       *[other] z { $count } členů
    }
server-members-select = Vybrat: { $name }
server-members-select-page = Vybrat všechny na této stránce
server-members-selected =
    { $count ->
        [one] Vybrán { $count } člen
        [few] Vybráni { $count } členové
       *[other] Vybráno { $count } členů
    }
server-members-signal-unusual-account = Neobvyklá aktivita účtu
server-members-stop = Zastavit
server-members-within-day = Posledních 24 hodin
server-members-within-hour = Poslední hodina
server-members-within-three-months = Poslední 3 měsíce
server-members-within-two-weeks = Posledních 14 dní
server-members-within-week = Posledních 7 dní
server-roles-display-level-2 = ÚR. 2
server-roles-display-magical = Dodejte rolím kouzlo
server-roles-display-magical-detail = Boosty odemknou nové styly rolí.
server-roles-display-unlock-boosting = Odemknout pomocí boostů
server-roles-list-manage-members = Spravovat členy
server-roles-list-no-match = Žádné role nenalezeny
server-roles-list-no-match-detail = Zkuste jiný název.
server-roles-list-view-role = Zobrazit roli
server-roles-members-none = Tuto roli zatím nikdo nemá
server-roles-members-none-detail = Přidejte členy a získají oprávnění této role.
role-permissions-activities = Používat aktivity
role-permissions-activities-detail = Umožňuje členům spouštět na serveru aktivity.
role-permissions-app-commands = Používat příkazy aplikací
role-permissions-app-commands-detail = Umožňuje členům používat příkazy s lomítkem a akce aplikací v nabídkách.
role-permissions-apps = Oprávnění aplikací
role-permissions-audit-log = Zobrazit protokol auditu
role-permissions-audit-log-detail = Umožňuje členům vidět, kdo na serveru co změnil.
role-permissions-ban = Banovat členy
role-permissions-ban-detail = Umožňuje členům banovat ostatní a mazat historii jejich zpráv.
role-permissions-change-nickname-detail = Umožňuje členům změnit si na tomto serveru vlastní jméno.
role-permissions-create-events = Vytvářet události
role-permissions-create-events-detail = Umožňuje členům vytvářet události a upravovat nebo rušit ty vlastní.
role-permissions-create-expressions-detail = Umožňuje členům přidávat emoji, nálepky a zvuky a upravovat nebo odebírat ty vlastní.
role-permissions-events = Oprávnění událostí
role-permissions-external-apps = Používat externí aplikace
role-permissions-external-apps-detail = Aplikace, které si členové přidali k účtu, tu mohou odpovídat veřejně. Když je volba vypnutá, vidí odpovědi jen oni.
role-permissions-external-sounds = Používat externí zvuky
role-permissions-external-sounds-detail = Umožňuje členům přehrávat zvuky ze soundboardů jiných serverů.
role-permissions-insights = Zobrazit statistiky serveru
role-permissions-insights-detail = Umožňuje členům vidět statistiky růstu a zapojení.
role-permissions-kick-detail = Umožňuje členům vyhazovat ostatní ze serveru. S novou pozvánkou se mohou vrátit.
role-permissions-manage-channels-detail = Umožňuje členům vytvářet, upravovat a mazat kanály.
role-permissions-manage-events = Spravovat události
role-permissions-manage-events-detail = Umožňuje členům upravovat a rušit události kohokoli.
role-permissions-manage-expressions-detail = Umožňuje členům upravovat a odebírat emoji, nálepky a zvuky kohokoli.
role-permissions-manage-nicknames-detail = Umožňuje členům měnit přezdívky ostatních.
role-permissions-manage-roles-detail = Umožňuje členům vytvářet, upravovat a mazat role pod jejich nejvyšší rolí a měnit oprávnění kanálů.
role-permissions-manage-server-detail = Umožňuje členům měnit název a nastavení serveru, vidět všechny pozvánky a přidávat aplikace.
role-permissions-no-match = Žádná oprávnění nenalezena
role-permissions-no-match-detail = Zkuste jiné slovo.
role-permissions-polls = Vytvářet ankety
role-permissions-polls-detail = Umožňuje členům vytvářet ankety.
role-permissions-priority-speaker = Prioritní mluvčí
role-permissions-priority-speaker-detail = Členové jsou lépe slyšet: když mluví, ostatní se ztlumí.
role-permissions-request-to-speak = Požádat o slovo
role-permissions-request-to-speak-detail = Umožňuje členům žádat o slovo v kanálech Stage.
role-permissions-slowmode = Obcházet pomalý režim
role-permissions-slowmode-detail = Umožňuje členům posílat zprávy bez čekání na pomalý režim.
role-permissions-soundboard = Používat soundboard
role-permissions-soundboard-detail = Umožňuje členům přehrávat zvuky ze soundboardu tohoto serveru.
role-permissions-stage = Oprávnění kanálů Stage
role-permissions-timeout-detail = Umožňuje členům dočasně zabránit ostatním psát, reagovat a mluvit.
role-permissions-view-channels-detail = Umožňuje členům vidět kanály kromě soukromých.
role-permissions-voice-messages = Posílat hlasové zprávy
role-permissions-voice-messages-detail = Umožňuje členům posílat hlasové zprávy.
role-permissions-voice-status = Nastavovat stav hlasového kanálu
role-permissions-voice-status-detail = Umožňuje členům vytvořit a měnit stav hlasového kanálu.
active-threads-none = Na tomto serveru nejsou žádná aktivní vlákna.
channel-menu-context-move-to = Přesunout do…
channel-menu-context-no-category = Bez kategorie
composer-placeholder-thread = Napsat zprávu do „{ $channel }“
message-menu-add-reaction = Přidat reakci
message-menu-speak = Přečíst zprávu nahlas
post-bar-follow = Sledovat
post-bar-following = Sledováno
post-bar-react = Reagovat na příspěvek
role-picker-none = Žádná role neodpovídá.
role-picker-search = Hledat role
server-menu-active-threads = Aktivní vlákna
server-menu-copy-info = Kopírovat údaje serveru
server-menu-copy-name = Kopírovat název serveru
server-menu-edit-server-profile = Upravit profil na serveru
split-close-chat = Zavřít
split-more = Další možnosti
split-open-full-view = Otevřít v plném zobrazení
timeline-voice-intro-start = Toto je začátek kanálu { $channel }.
timeline-voice-intro-title = Vítejte v kanálu { $channel }!
user-menu-contents-invite-to-server = Pozvat na server
channel-invites-subtitle = Pozvánky, které otevřou tento kanál.
channel-menu-overview-bitrate = Datový tok
channel-menu-overview-bitrate-detail = Hodnota nad 64 kb/s může dělat potíže lidem s pomalým připojením.
channel-menu-overview-hide-after-detail = Nová vlákna po této době bez aktivity zmizí ze seznamu kanálů.
channel-menu-overview-user-limit = Limit uživatelů
channel-menu-overview-user-limit-detail = Omezuje, kolik lidí se může připojit do tohoto hlasového kanálu. Členové s oprávněním Přesouvat členy limit obejdou a mohou přesunout i ostatní.
channel-menu-overview-user-limit-none = Bez limitu
channel-menu-overview-video-auto = Automaticky
channel-menu-overview-video-full = 720p
channel-menu-overview-video-quality = Kvalita videa
channel-permissions-help = Potřebujete pomoct s oprávněními?
channel-permissions-manage-channel = Spravovat kanál
channel-permissions-manage-channel-detail = Umožňuje členům měnit název, popis a textová nastavení tohoto kanálu. Mohou kanál také smazat.
channel-permissions-manage-permissions-detail = Umožňuje členům měnit oprávnění tohoto kanálu.
channel-permissions-manage-webhooks-detail = Umožňuje členům v tomto kanálu vytvářet, upravovat a mazat webhooky, které sem mohou posílat zprávy z jiných aplikací nebo webů.
channel-permissions-not-synced = Oprávnění nejsou synchronizovaná s kategorií: { $category }
channel-permissions-subtitle = Pomocí oprávnění určíte, kdo co může v tomto kanálu dělat.
channel-permissions-subtitle-category = Pomocí oprávnění určíte, kdo co může v této kategorii dělat.
channel-permissions-sync-now = Synchronizovat
channel-permissions-synced = Oprávnění jsou synchronizovaná s kategorií: { $category }
channel-permissions-title = Oprávnění kanálu
channel-permissions-title-category = Oprávnění kategorie
channel-permissions-view-channel = Zobrazit kanál
channel-permissions-view-channel-detail = Umožňuje členům tento kanál ve výchozím stavu vidět. Když to vypnete pro @everyone, kanál bude soukromý.
forum-settings-module-1-week = 1 týden
forum-settings-module-24-hours = 24 hodin
forum-settings-module-3-days = 3 dny
composer-placeholder-voice = Zpráva do { $channel }
server-file-picker-busy = Nejprve zavřete předchozí dialog pro výběr souboru.
server-file-preparation-interrupted = Příprava souboru byla přerušena. Vyberte jej znovu.
server-file-open-error = Vybraný soubor se nepodařilo otevřít.
server-file-regular-required = Vyberte běžný soubor.
server-file-read-error = Vybraný soubor se nepodařilo přečíst.
server-file-image-format = Vyberte obrázek ve formátu PNG, JPEG, GIF nebo WebP.
server-file-image-decode-error = Formát obrázku není podporován nebo je obrázek příliš velký.
server-file-image-prepare-error = Obrázek se nepodařilo připravit.
server-file-manage-denied = Tento server už nemůžete spravovat.
server-guide-response-invalid = Odpověď týkající se průvodce serverem byla neplatná.
server-guide-queue-error = Požadavek týkající se průvodce serverem se nepodařilo zařadit do fronty. Zkuste to znovu.
server-members-ban-partial-error = Discord nemohl některým z vybraných členů zakázat přístup.

section-user = Uživatelská nastavení

theme-maker-description = Upravte si ho podle sebe. Změny uvidíte přímo v konverzacích.

settings-text-sizes = Velikost textu

account-badge-bot = BOT
# Context: name

channel-list-heading-message-requests = Žádosti o zprávy
# Context: label

message-request-ignore-tooltip = Ignorovat žádost
# Context: label

channel-browser-subtitle = Vyber, které kanály se zobrazí v seznamu kanálů.

channel-menu-context-favorites-are-saved-on-this-device = Oblíbené položky jsou uloženy v tomto zařízení.
# Context: context

channel-permissions-add-allows-members-to-change-channel-permissions = Umožňuje členům měnit oprávnění kanálu.
# Context: add

channel-permissions-add-allows-members-to-edit-channel-settings-and-delete-channels = Umožňuje členům upravovat nastavení kanálu a mazat kanály.
# Context: add

channel-permissions-add-allows-members-to-view-these-channels = Umožňuje členům zobrazit tyto kanály.
# Context: add

channel-permissions-targets-add-member = Přidat člena
# Context: targets

channel-permissions-targets-member-id = ID člena
# Context: targets

channel-permissions-targets-role = Role
# Context: targets

channel-permissions-targets-search-roles-or-loaded-members = Vyhledejte role nebo načtené členy

fonts-show-the-quick-brown-fox-jumps-over-the-lazy-dog-0123456789 = Rychlá hnědá liška přeskakuje líného psa. 0123456789
# Context: show

group-menu-menu-mute-notifications-until-you-unmute-this-conversation = Ignorovat oznámení, dokud nezrušíte ignorování této konverzace.
# Context: menu

group-menu-menu-pinned-direct-messages-are-saved-on-this-device = Připnuté přímé zprávy se ukládají do tohoto zařízení.
# Context: menu

keybinds-show-voice-global-availability = Globální dostupnost
# Context: show_voice

messaging-permissions-tab-connected-games = Propojené hry
# Context: label

messaging-permissions-tab-direct-messages = Přímé zprávy
# Context: label

messaging-permissions-tab-friend-requests = Žádosti o přátelství
# Context: label

messaging-permissions-tab-spam = Filtry spamu

notification-settings-notification-settings-open = Otevřít
# Context: notification_settings

notification-settings-notification-settings-ringtones-call-devices-and-microphone-processing = Zpracování vyzváněcích tónů, hovorových zařízení a mikrofonu.
# Context: notification_settings

notification-settings-notification-settings-voice-video = Hlas a video
# Context: label

post-menu-context-add-to-favorites = Přidat do oblíbených
# Context: context

post-menu-context-favorites-are-saved-on-this-device = Oblíbené položky jsou uloženy v tomto zařízení.
# Context: context

post-menu-context-remove-from-favorites = Odebrat z oblíbených
# Context: context

profiles-more-menu-add-friend-nickname = Přidat přezdívku přítele
# Context: more_menu

profiles-more-menu-add-note = Přidat poznámku
# Context: more_menu

profiles-more-menu-block = Blok

profiles-username-unavailable = Uživatelské jméno se načte po otevření profilu

profiles-ignore-hint = Použije nastavení Ignorovat na Discordu bez blokování. Uživatel nebude upozorněn.

profiles-report-hint = Otevře formulář podpory Discordu v prohlížeči a zkopíruje do schránky ID uživatele

profiles-more-menu-edit-friend-nickname = Upravit přezdívku přítele

profiles-more-menu-mute-this-direct-message-s-notifications-until-you-unmute-it = Vypněte oznámení této přímé zprávy, dokud je nezrušíte.
# Context: more_menu

profiles-more-menu-no-open-direct-message-with-this-user = Žádná otevřená přímá zpráva s tímto uživatelem.
# Context: more_menu

profiles-more-menu-private-nicknames-are-available-for-confirmed-friends = Pro potvrzené přátele jsou k dispozici soukromé přezdívky.
# Context: more_menu

profiles-more-menu-unblock = Odblokovat
# Context: more_menu

server-admin-dialog-kick-member = Vykopnout člena
# Context: dialog

server-admin-member-card-invite = Pozvat
# Context: member_card

server-admin-member-card-member-actions = Akce členů
# Context: member_card

server-admin-member-card-member-details = Podrobnosti o členech
# Context: member_card

server-admin-member-menu-block = Blok
# Context: member_menu

server-admin-member-menu-roles = Role
# Context: member_menu

server-admin-member-menu-unblock = Odblokovat
# Context: members

server-admin-members-first-page = První stránka
# Context: members

server-admin-members-joined-in-the-last-7-days = Připojeno během posledních 7 dnů
# Context: members

server-admin-members-next-page = Další stránka
# Context: members

server-admin-members-of = z
# Context: members

server-roles-display-this-is-how-members-with-this-role-appear = Takto se objevují členové s touto rolí.
# Context: display

server-roles-editor-back-to-roles = ← Zpět na Role
# Context: editor

server-roles-editor-choose-role = Vyberte roli
# Context: editor

server-roles-editor-delete-role = Smazat roli
# Context: editor

server-roles-editor-edit-role = UPRAVIT ROLE
# Context: editor

server-roles-editor-role-actions = Akce rolí
# Context: editor

server-roles-list-edit-role = Upravit roli
# Context: list

server-roles-list-members = ČLENOVÉ
# Context: list

server-roles-list-roles-2 = ROLE
# Context: list

server-roles-members-showing = Zobrazení
# Context: navigation

server-roles-navigation-back = ← ZPĚT
# Context: navigation

server-roles-navigation-create-role = Vytvořit roli
# Context: permissions

settings-chat-settings-emoji = Emoji
# Context: chat_settings

updates-update-log = Historie aktualizací
# Context: update_settings

user-menu-contents-mute-this-direct-message-s-notifications-until-you-unmute-it = Vypněte oznámení této přímé zprávy, dokud je nezrušíte.
# Context: contents

user-menu-contents-no-open-direct-message-with-this-user = Žádná otevřená přímá zpráva s tímto uživatelem.
# Context: contents

user-menu-contents-pinned-direct-messages-are-saved-on-this-device = Připnuté přímé zprávy se ukládají do tohoto zařízení.
# Context: contents

user-menu-contents-private-nicknames-are-available-for-confirmed-friends = Pro potvrzené přátele jsou k dispozici soukromé přezdívky.
# Context: contents

user-menu-contents-remove-this-conversation-from-your-dm-list-messages-are-kept = Odeberte tuto konverzaci ze seznamu DM. Zprávy se uchovávají.
# Context: contents

voice-server-unmute = Zrušit ztlumení na serveru

voice-voice-participant-menu-unmute = Zrušit ztlumení
# Context: voice_participant_menu

onboarding-show-title = Vítej na serveru { $server }
# Context: show

onboarding-show-subtitle = Odpověz na pár otázek a přijmi pravidla, abys mohl(a) začít psát.
# Context: show

onboarding-show-this-server = tento server
# Context: body

onboarding-prompt-pick-one = Vyber jednu možnost
# Context: prompt

onboarding-prompt-pick-any = Vyber všechny, které platí
# Context: rules

onboarding-field-agree = Přečetl(a) jsem si pravidla a souhlasím s nimi

server-members-header-subtitle = Prohlížejte, vyhledávejte a spravujte lidi na tomto serveru.

join-server-title-create-your-server = Vytvořte si server

join-server-subtitle-create-your-server = Server je místo, kde se scházíte s přáteli. Vytvořte si vlastní a začněte povídat.

join-server-title-tell-us-more = Řekněte nám víc o svém serveru

join-server-subtitle-tell-us-more = Je váš nový server pro pár přátel, nebo pro větší komunitu?

join-server-title-customize = Přizpůsobte si server

join-server-subtitle-customize = Dejte novému serveru název a ikonu. Později je můžete změnit.

join-server-action-please-wait = Počkejte prosím…

join-server-action-join-server = Připojit se k serveru

join-server-action-check-invite = Zkontrolovat pozvánku

voice-profile-voice-isolation = Izolace hlasu

voice-profile-voice-isolation-detail = Automatické potlačení šumu, potlačení ozvěny a automatické zesílení řeči.

voice-profile-studio = Studio

voice-profile-studio-detail = Otevřený mikrofon bez potlačení šumu, potlačení ozvěny nebo automatického zesílení.

voice-profile-custom = Vlastní

voice-profile-custom-detail = Vyberte si potlačení šumu, citlivost a zpracování.

voice-rnnoise-fallback = RNNoise je aktivní: toto zařízení je na DeepFilterNet příliš vytížené.

voice-microphone-gain = Zesílení mikrofonu

voice-speaker-volume = Hlasitost reproduktoru

voice-stop-preview = Zastavit náhled

voice-preview-camera = Náhled kamery

voice-looking-for-cameras = Hledám kamery...

notification-sound-new-message = Nová zpráva

notification-sound-new-message-current-channel = Nová zpráva v kanálu, který právě čtu

notification-sound-incoming-ring = Příchozí vyzvánění

notification-sound-outgoing-ring = Odchozí vyzvánění

notification-sound-microphone-muted = Mikrofon ztlumen

notification-sound-microphone-unmuted = Mikrofon zapnut

notification-sound-deafen = Ztlumení zvuku

notification-sound-undeafen = Zrušení ztlumení zvuku

messaging-permissions-filter-all-spam = Filtrovat veškerý spam

messaging-permissions-filter-non-friends = Filtrovat zprávy od lidí, kteří nejsou přátelé

messaging-permissions-filter-non-friends-recommended = Doporučeno

messaging-permissions-dont-filter-spam = Nefiltrovat spam

messaging-permissions-allow-dms = Povolit přímé zprávy od ostatních členů serveru

messaging-permissions-filter-requests = Filtrovat zprávy od členů serveru, které možná neznám

messaging-permissions-filter-requests-detail = Přesunout zprávy od lidí, které možná neznáte, do Žádostí o zprávy.

extensions-create-theme = Vytvořit motiv

extensions-more = Více

extensions-refresh = Obnovit

extensions-import-package = Importovat balíček…

extensions-install-theme = Nainstalovat motiv

extensions-review-and-enable = Zkontrolovat a povolit

server-invite-copied = Zkopírováno

server-invite-copy = Kopírovat

server-invite-create-link-prompt = Vytvořte odkaz ke sdílení

updates-not-checked = Aktualizace zatím nebyly zkontrolovány.

voice-view-voice-channel = Zobrazit hlasový kanál

voice-you-are-streaming = Streamujete

voice-watching = Sledujete

voice-you-are-already-streaming = V tomto kanálu už streamujete

voice-stop-watching-before-opening-another = Před otevřením dalšího streamu zastavte sledování

voice-join-channel-before-watching = Před sledováním se připojte k tomuto hlasovému kanálu

voice-stream-no-longer-live = Tento stream už není živý

voice-could-not-join-stream-channel = Nepodařilo se připojit k hlasovému kanálu tohoto streamu

voice-leave-current-call-before-watching = Před sledováním tohoto streamu opusťte aktuální hovor

voice-stream-not-available-in-connected-channel = Tento stream není v připojeném hlasovém kanálu dostupný

voice-your-screen-local-preview = Vaše obrazovka · místní náhled

voice-click-or-escape-to-return-grid = Kliknutím nebo klávesou Escape se vrátíte na mřížku

notification-sound-camera-on = Zapnutí kamery

notification-sound-screen-share-started = Sdílení obrazovky zahájeno

notification-sound-call-joined = Připojeno k hovoru

notification-sound-user-left-call = Uživatel opustil hovor

notification-sound-viewer-joined-stream = Ke streamu se připojil divák

messaging-permissions-friend-server-members = Členové serveru

messaging-permissions-friend-server-members-detail = Pouze ze serverů, kde také povolujete přímé zprávy.

messaging-permissions-personalized-requests = Zobrazovat personalizované zprávy

messaging-permissions-personalized-requests-detail = Zobrazovat personalizované zprávy u příchozích žádostí o přátelství. Pokud žádost přijmete, zpráva se i tak zobrazí ve vašich přímých zprávách.

messaging-permissions-game-friend-dms-detail = Umožněte přátelům z propojených her posílat vám přímé zprávy a pozvánky ke hře, i když hra není spuštěná.

messaging-permissions-game-dms-shared = Zobrazovat pouze přímé zprávy od lidí, kteří hru také hrají

messaging-permissions-game-dms-none = Nezobrazovat přímé zprávy

keybinds-section-navigation-desc = Pohybujte se v Sereinu bez sahání na myš.

keybinds-section-chat-desc = Provádějte akce v otevřené konverzaci.

keybinds-section-messages-desc = Zkratky editoru jsou aktivní jen při psaní.

keybinds-section-text-formatting = Formátování textu

keybinds-section-text-formatting-desc = Použijte nebo odeberte formátování v editoru.

keybinds-section-development-desc = Zkopírujte informace o sestavení a prostředí pro hlášení problému.

keybinds-section-voice-desc = Ovládejte mikrofon, když je Serein aktivní. Push to Talk se nastavuje v Hlas a video.

keybinds-ptt-release-delay = Zpoždění uvolnění Push to Talk

keybinds-ptt-release-delay-desc = Po uvolnění klávesy ještě chvíli vysílejte, aby se konec věty neuřízl. Při dalším stisku se časovač resetuje.

keybinds-ms-suffix =  ms

keybinds-already-bound-to = Již je přiřazeno k akci { $action }.

voice-no-stream-preview = Náhled streamu není k dispozici

voice-not-in-this-channel = V tomto hlasovém kanálu nejste.

voice-join-channel-to-watch = Připojte se k hlasovému kanálu a sledujte tento stream.

voice-stream-join-channel-failed = Nepodařilo se připojit k hlasovému kanálu tohoto streamu

ext-cap-chat-draft-read = Číst můj koncept a navrhovat změny textu

ext-cap-chat-input-read-visible = Číst viditelný text rozšíření v poli zprávy

ext-cap-chat-timeline-read = Číst načtené zprávy a stav kanálu

ext-cap-ui-selection-read = Číst, který kanál je otevřený a které servery/kanály jsou načtené

ext-cap-theme-settings-read = Číst zvolená nastavení motivu a dostupné motivy rozšíření

ext-cap-extension-catalog-read = Číst, která rozšíření jsou nainstalovaná a zapnutá

ext-cap-profile-read = Číst můj profil a profily, které Serein už načetl

ext-cap-presence-read = Číst načtený stav přítomnosti uživatelů

ext-cap-member-roles-read = Číst načtená ID rolí členů

ext-cap-role-permissions-read = Číst načtené role a přepsání oprávnění kanálu

ext-cap-auth-session-read = Číst, které přihlášení Discordu je aktivní

ext-cap-voice-state-read = Číst moje vlastní hlasové připojení a nastavení zařízení

ext-cap-ui-toast = Zobrazit malý stavový text v aplikaci

ext-cap-message-metadata-read = Číst načtený text embedů, samolepek a metadata odkazů na zprávy

ext-cap-forum-data-read = Číst načtené souhrny fór a vláken

ext-cap-channel-metadata-read = Číst načtená témata kanálů, kategorie, podrobnosti vláken a oprávnění

ext-cap-member-details-read = Číst načtené členy serveru, role a profily serveru

ext-cap-message-context-read = Číst načtené odpovědi, zmínky, metadata příloh a reakce

ext-cap-timeline-read = Číst načtené zprávy v aktivní konverzaci

ext-cap-members-read = Číst načtené členy aktivní konverzace

ext-cap-friends-management-actions = Navrhnout změny přátel, blokování, přezdívky a poznámky ke schválení

ext-cap-navigation-actions = Navrhnout otevření konverzací, profilů, hledání a zobrazení aplikace

extensions-default-description = Přidejte do svých konverzací nový nástroj.

voice-switch-calls-title = Přepnout hovory?

voice-stay-in-call = Zůstat v hovoru

voice-join-voice = Připojit se k hlasu

voice-join-call = Připojit se k hovoru

voice-decline = Odmítnout

voice-preview-title = Náhled hlasu

voice-call-failed = Hovor se nezdařil

voice-connected = Hlas připojen

voice-connecting = Připojování…

voice-switch-to-channel = Přepnout na tento hlasový kanál

status-paste-cancelled = Vložení zrušeno; zaměřte zprávu a vložte znovu

status-paste-too-large = Vložený text překračuje limit konceptu

status-cancel-reply-before-restore = Před obnovením této zprávy zrušte aktuální odpověď

status-text-restored-reselect-attachment = Text obnoven; před dalším odesláním znovu vyberte přílohu

status-clear-draft-before-restore = Před obnovením čekajícího textu ponechte nebo vymažte stávající koncept

status-no-mention-permission = V tomto kanálu nemáte oprávnění nikoho zmiňovat.

status-draft-budget-full = Limit konceptů je plný. Před obnovením čekajícího textu vymažte existující koncept

status-earlier-message = dřívější zpráva

voice-camera-settings = Nastavení kamery

voice-noise-suppression-desc = Potlačení hluku lokálně snižuje zvuky klávesnice, dýchání a ventilátorů.

voice-selected-channel = vybraný kanál

voice-switch-calls-body = Už jste v jiném hovoru. Opustit ho a připojit se k { $name }?

voice-call-switch-cancelled = Přepnutí hovoru zrušeno: předchozí hovor se ještě neodpojil. Zkuste se připojit znovu.

status-finish-edit-before-sticker = Před odesláním samolepky dokončete nebo zrušte úpravu.

status-wait-upload-before-sticker = Před odesláním samolepky počkejte na dokončení nahrávání.

status-finish-edit-before-gif = Před odesláním GIFu dokončete nebo zrušte úpravu.

status-send-unavailable = Odesílání není dostupné s aktuálním připojením nebo oprávněními

status-mention-will-not-fit = Zmínka se nevejde. Zkraťte zprávu nebo uvolněte místo v konceptu.

status-formatting-will-not-fit = Formátování se nevejde. Zkraťte zprávu nebo uvolněte místo v konceptu.

status-edit-kept-wait = Úprava zachována. Počkejte na aktuální zprávu a připojení a zadejte neprázdný text.

status-no-message-box-mention = Toto zobrazení nemá pole pro zprávu, takže zmínka nebyla přidána.

status-cached-history-awaiting-sync = Historie z mezipaměti · čeká se na synchronizaci

status-conversation-unavailable = Konverzace není dostupná

status-opened-from-archive = Otevřeno z archivu

status-emoji-will-not-fit = Emoji se nevejde. Zkraťte tuto zprávu nebo uvolněte místo v konceptu.

status-image-share-no-attach = Přikládání obrázků zde není k dispozici; přidejte text a odešlete pojmenovaný odkaz.

status-message-not-returned = Zpráva nebyla vrácena; mohla být odstraněna nebo se stát nedostupnou

status-no-permission-use-command = V tomto kanálu nemáte oprávnění použít tento příkaz.

status-finish-edit-upload-before-slash = Před použitím lomítkového příkazu dokončete úpravy nebo nahrávání.

status-remove-attachments-before-msg = Před použitím /msg odešlete nebo odeberte vybrané přílohy.

status-wait-previous-dm = Počkejte, až se otevře předchozí přímá zpráva.

status-clear-draft-space-before-msg = Před použitím /msg uvolněte místo pro koncepty. Váš koncept byl zachován.

status-open-dm-first-or-choose-friend = Nejprve otevřete DM s tímto uživatelem, nebo vyberte přítele pomocí /msg.

status-dm-opened-review-enter-send = Přímá zpráva byla otevřena. Zkontrolujte zprávu a odešlete ji klávesou Enter.

status-choose-command-before-run = Před spuštěním vyberte příkaz ze seznamu.

status-slash-command-too-long = Výsledek lomítkového příkazu překračuje limit délky zprávy.

status-slash-gif-sticker-too-long = Při hledání GIFu nebo nálepky použijte nejvýše 64 znaků.

status-slash-msg-recipient-required = Zvolte příjemce: /msg @user [zpráva]

status-slash-text-required = Za lomítkový příkaz přidejte nějaký text.

status-slash-command-budget-exceeded = Lomítkový příkaz překračuje vstupní rozpočet relace. Váš koncept byl zachován.

status-wait-current-dm-action = Počkejte, až se dokončí aktuální akce přímé zprávy

status-calls-unavailable-session = Hovory nejsou v této relaci dostupné

status-dm-action-unavailable-kept = Tato akce přímé zprávy není dostupná; vaše zpráva byla zachována

status-clear-draft-space-before-profile-open = Před otevřením chatu uvolněte místo pro koncepty; zpráva z profilu byla zachována

extensions-ui-toolbar-refresh = Obnovit

extensions-ui-toolbar-import-package = Importovat balíček…

extensions-ui-toolbar-create-theme = Vytvořit motiv

extensions-ui-toolbar-more = Více

extensions-ui-card-body-install-theme = Nainstalovat motiv

extensions-ui-card-body-use-theme = Použít motiv

extensions-ui-card-body-edit-theme = Upravit motiv

settings-account-page-exit-preview = Ukončit náhled

extension-description-anonymise-file-names = Přílohy dostanou náhodný název. Soubory s názvem začínajícím na emoji- nebo sticker- si ponechají původní název.

extension-description-clear-urls = Automaticky odstraní sledovací prvky z URL adres, které odešlete. Dostupné na všech platformách.

extension-description-copy-emoji-markdown = Kopírujte emoji jako formátované řetězce jako <:blobcatcozy:1026533070955872337> z výběru emoji a reakcí.

extension-description-reverse-image-search = Vyhledejte libovolný obrázek pomocí Google Lens, Bing, Yandex, TinEye nebo SauceNAO z kontextové nabídky.

extensions-ui-card-body-retry-cleanup = Zkusit vyčištění znovu

join-server-audience-skip-this-question = Přeskočit tuto otázku

voice-fullscreen-hint = Zobrazit sdílenou obrazovku přes celou obrazovku

voice-join-listen-hint = Připojte se a poslouchejte. V tomto kanálu nelze mluvit.

voice-camera-off-offline-preview = V offline náhledu je kamera vypnutá

voice-share-camera-with-call = Sdílet vybranou kameru v tomto hovoru

voice-stop-sharing-screen = Ukončit sdílení obrazovky

voice-share-screen-or-window = Sdílet obrazovku nebo okno

voice-screen-share-requires-desktop = Sdílení obrazovky vyžaduje aktivní hovor, oprávnění k videu a podporovaný počítač.

voice-share-your-screen = { screen-show-share-your-screen }

voice-live = { voice-live-badge-live }

notifications-home-friend-requests = { $count ->
    [one] { $count } žádost o přátelství
    [few] { $count } žádosti o přátelství
   *[other] { $count } žádosti o přátelství
    }

notifications-home-message-requests = { $count ->
    [one] { $count } žádost o zprávu
    [few] { $count } žádosti o zprávy
   *[other] { $count } žádostí o zprávy
    }
