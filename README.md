# Swiss Army Tool

Portables, natives Windows-Tray-Tool in Rust/Win32. Keine Installation oder
zusätzliche Runtime erforderlich. Die `config.json` liegt neben der EXE; der
eigene Registry-Schreibzugriff betrifft nur den optionalen Autostart-Eintrag
`SwissArmyTool`. Bestehende SleepInX-Konfigurationen werden weiter eingelesen.

## Bedienung

- Linksklick: **Swiss Army Tool** mit den Abschnitten **Sleep In X** und
  **ICA Watcher**. Minuten eingeben, **Energiesparen**, **Ruhezustand** oder
  **Herunterfahren** auswählen und mit Enter oder **Starten** bestätigen.
- Der zuletzt gültige Minutenwert wird automatisch gespeichert (1–10080).
- Die zuletzt gewählte Aktion wird ebenfalls in `config.json` gespeichert.
  Ohne gespeicherte Auswahl ist **Energiesparen** voreingestellt.
- **Stoppen** bricht ab. Start/Stop ändern weder Position noch Größe des Fensters.
- Unter der Timer-Zeile setzen zwei Schaltflächen den Windows-Display-Timeout
  direkt auf **1 Minute** oder den unter **SleepInX** eingestellten Minutenwert.
- Rechtsklick: natives Kontextmenü mit **Einstellungen** und **Beenden**.
- **Einstellungen** öffnet ein eigenständiges Fenster mit drei bebilderten Tabs:
  - **Allgemein / General** (erster Tab): Autostart, Hell/Dunkel/System und Deutsch/Englisch.
  - **SleepInX**: Display-Timeout und optionale Hue-Sync-Pause.
  - **ICA Watcher**: Ordner, Überwachung und Alters-/Löschregeln.
- Das Einstellungsfenster bleibt bei Fokusverlust offen. **Speichern** übernimmt
  die Eingabefelder und schließt es. Sprache und Theme, Überwachung sowie
  hinzugefügte/entfernte Ordner werden sofort gespeichert. Sprach- und
  Themewechsel übernehmen auch die übrigen gültigen Einstellungsfelder.
- Klick außerhalb oder Esc schließt das Popup, nicht den laufenden Timer.
- Während des Timers beträgt der Display-Timeout eine Minute (Netz/Akku).
  Abbruch, Beenden und Ablauf stellen den konfigurierten Wert wieder her
  (Standard: 10 Minuten). Bei Ablauf wird ausschließlich die gewählte Aktion
  ausgeführt: Sleep (Energiesparen), Hibernate (Ruhezustand) oder Shutdown
  (Herunterfahren). Fehler werden als Tray-Benachrichtigung gemeldet; es gibt
  keinen automatischen Wechsel auf eine andere Aktion.
- Alle Anwendungstexte sind Deutsch/Englisch umschaltbar, einschließlich
  Energieaktionen und Fehlermeldungen. Eigennamen bleiben unverändert.
  Windows-eigene Dialogelemente und Betriebssystem-Fehlerdetails verwenden
  gegebenenfalls die Windows-Anzeigesprache.
- **Systemeinstellung folgen** reagiert auch auf Windows-Themewechsel.

## ICA Watcher

- Läuft auf einem eigenen Hintergrundthread; funktioniert auch ohne offenes Fenster.
- Ein oder mehrere Ordner werden alle 500 ms direkt (nicht rekursiv) geprüft.
  `.ica` wird unabhängig von Groß-/Kleinschreibung erkannt.
- **Überwachung aktiv** im Tray-Popup und im Einstellungstab sind sofort
  synchronisiert und bleiben über Neustarts gespeichert.
- Beim Aktivieren bzw. Hinzufügen eines Ordners werden vorhandene Dateien nur
  erfasst, nicht nachträglich geöffnet. Neu hinzukommende Dateien werden nach
  zwei unveränderten Beobachtungen und mindestens einer Sekunde ohne Änderung
  genau einmal über die Windows-Dateizuordnung geöffnet. Leere Dateien werden
  nicht geöffnet. Während der Übergabe werden gleichzeitige Schreiber ausgeschlossen.
- **Maximales Dateialter zum Öffnen**: Sekunden seit der letzten Dateiänderung,
  Standard **60**, gültig **1–999999999**. Ältere Dateien werden nicht geöffnet.
  Eine passende `.ica`-Dateizuordnung, üblicherweise Citrix Workspace, ist erforderlich.
- **Alte .ica-Dateien automatisch löschen** ist standardmäßig **aus**.
  Nur wenn aktiv, ist das Feld **Mindestalter für Löschung** bedienbar
  (Standard **3600 Sekunden**, gleicher gültiger Zahlenbereich).
- Die Bereinigung gilt auch für bereits vorhandene ICA-Dateien in den ausgewählten
  Ordnern. Sowohl Erstellungs- als auch Änderungszeit müssen alt genug sein.
  Nach erfolgreichem Öffnen gelten zusätzlich mindestens fünf Sekunden Schonfrist.
  Andere Dateitypen, Unterordner und symbolische Verknüpfungen bleiben unberührt.
  Bei deaktivierter Überwachung wird weder geöffnet noch gelöscht.
- Nur vertrauenswürdige Ordner auswählen: neue ICA-Dateien werden ohne weitere
  Rückfrage gestartet; die optionale Löschung ist dauerhaft.
- Nicht erreichbare Ordner, fehlgeschlagene Öffnungen und Löschfehler werden
  als übersetzte Tray-Warnungen gemeldet und ohne Warnungsflut erneut versucht.

## Icons

Originales Taschenmesser-App-Icon sowie eigene Mond-, Zahnrad- und
Ordner/Auge-Icons unter `assets/` (PNG und mehrstufiges ICO).
Reproduzierbare Erzeugung: `python tools/generate_icons.py` (benötigt Pillow).
Die Assets sind eingebettet; für Build und Betrieb wird Python nicht benötigt.

## Philips Hue Sync Desktop

Die Hue-Integration ist **optional** und nur für Nutzer von **Philips Hue Sync
Desktop** gedacht. Swiss Army Tool funktioniert vollständig ohne Hue Sync; wer die
Integration nicht einschaltet, muss nichts konfigurieren.

Wenn die Option **„Philips Hue Sync während Timer pausieren“** in den
Einstellungen aktiviert ist, pausiert Swiss Army Tool die Lichtsynchronisierung,
während der Timer läuft. So werden die Lampen nicht weiter passend zum
Bildschirminhalt synchronisiert, obwohl der Bildschirm während des Timers
gegebenenfalls ausgeschaltet wird. War Hue Sync vor dem Timer aktiv, wird es
beim Abbruch, Beenden oder Ablauf des Timers wieder gestartet. War es vorher
aus, bleibt es aus.

Dafür muss in Hue Sync unter **Einstellungen → Allgemein →
App-Konnektivität** die **Fernsteuerung** aktiviert sein. Die Verbindung bleibt
lokal (`127.0.0.1`, Port aus der Hue-Sync-Konfiguration). Swiss Army Tool bestätigt
den Zustand über Hue Sync; es friert keine Prozesse ein. Fehler werden über
eine Tray-Benachrichtigung gemeldet. Die Hue-Sync-Konfiguration wird lediglich
gelesen, nicht verändert.

## Build und Tests

Rust MSVC-Toolchain und Windows SDK:

```powershell
cargo build --release
cargo test
python tests/windows_smoke.py target/release/SwissArmyTool.exe
```

## GitHub Release erstellen

Das Skript benötigt die GitHub CLI (`gh`). Falls sie noch nicht installiert
ist, installiere sie unter Windows mit:

```powershell
winget install --id GitHub.cli
```

Öffne nach der Installation ein neues PowerShell-Fenster und melde dich bei
GitHub an:

```powershell
gh auth login
```

Das Skript baut die Release-Version und lädt die EXE als Download zum GitHub
Release hoch. Der Tag wird standardmäßig aus der Version in `Cargo.toml`
gebildet (z. B. `v1.0.0`).

```powershell
.\release.ps1 -ReleaseNote "Fehlerbehebungen und Verbesserungen"
```

Optional kann ein eigener Tag angegeben werden:

```powershell
.\release.ps1 -ReleaseNote "Fehlerbehebungen" -Tag v1.0.1
```

Der Windows-Smoke-Test verwendet eine temporäre Kopie und einen separaten Desktop,
prüft Timer, Speicherung von Eingabe und Aktion, bündige Eingabezeile,
unveränderte Fenstergeometrie, natives Kontextmenü, Tabs, Fokusverlust,
Sprach-/Themewechsel, Eingabeprüfung, nativen Ordnerdialog, Hinzufügen/Entfernen
von Ordnern, beide Überwachungsschalter und die Hintergrund-Bereinigung
mehrerer ausschließlich temporärer Testordner. Die produktive Dateizuordnung
wird nicht verändert; Dateistarts werden in den Rust-Tests mit einem Test-Handler
geprüft, ohne eine Citrix-Sitzung zu starten.
Dabei werden die Display-Timeouts kurz verändert und anschließend wiederhergestellt.
Keine der drei Energieaktionen wird im Test ausgelöst.
Mit `--screenshots` werden zusätzlich UI-Aufnahmen im temporären Testordner
gespeichert (benötigt Pillow).

Optionaler Hue-Live-Test (pausiert die Synchronisierung kurz und stellt sie wieder her):

```powershell
cargo test live_pause_and_restore -- --ignored
```
