[English](Projects-and-backups) · **Deutsch**

![Die Projektübersicht](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/projects.jpg)

## Die Projektübersicht

Das Haus-Symbol oben links bringt dich zu deinen Projekten: suchen, öffnen, duplizieren, umbenennen oder in den Papierkorb legen. **Projektordner** öffnet den Ordner auf der Festplatte; einen anderen kannst du unter **Einstellungen → Projekte** wählen.

Ein Projekt ist eine einzelne `.elapse`-Datei (Projekte aus Cutline-Zeiten enden auf `.cutline` und öffnen sich genauso). Sie speichert deinen Schnitt, nicht dein Material – die Videodateien bleiben, wo sie sind. Die Datei ist reines JSON, nichts hält dich fest.

Ein Projekt aus einer älteren Version wird beim ersten Öffnen umgewandelt. Elapse behält die Datei, wie sie war, daneben, mit der alten Formatnummer am Ende des Namens (zum Beispiel `name.cutline.v6`). Ältere Versionen von Elapse können ein Projekt, das von einer neueren gespeichert wurde, nicht öffnen.

## Speichern

Elapse speichert von selbst, während du arbeitest, im Hintergrund. Zusätzlich legt es **Sicherungen** an: standardmäßig alle fünf Minuten eine, die letzten 30. **Menü → Sicherungen** listet sie auf und stellt eine mit einem Klick wieder her.

## Fehlende Medien

Hast du eine Datei verschoben oder umbenannt, bleiben ihre Clips erhalten und werden als fehlend angezeigt. Mit **Menü → Medien neu verknüpfen** zeigst du auf den neuen Ort.

## Vorlagen

**Menü → Als Vorlage speichern** hebt ein Projekt auf – oder nur ein Intro, eine Endkarte, eine Bauchbinde – zur Wiederverwendung. **Aus Vorlage einfügen** setzt eine in das aktuelle Projekt ein; die Projektübersicht bietet Vorlagen an, wenn du ein neues Projekt anlegst.

## Ein Projekt archivieren

**Menü → Projekt archivieren** kopiert das Projekt samt allen Dateien, die es nutzt, in einen Ordner – Medien, Schriften, Freisteller-Masken und LUT-Dateien. Nutze es, um ein Projekt auf einen anderen Computer zu bringen oder ein fertiges Video mit allem, was es braucht, aufzubewahren.

## Aus einem anderen Editor importieren

**Menü → Projekt aus anderem Programm importieren** holt Projekte aus CapCut und aus Final Cut Pro (FCPXML) herein. Der Import zeigt jeden Schritt und lässt sich abbrechen. Am Ende siehst du, was übernommen wurde und was nicht. Clips, deren Datei fehlt, bleiben erhalten und können neu verknüpft werden.

## Wo deine Daten liegen

| | Windows | Linux |
|---|---|---|
| Projekte, Einstellungen, deine Bibliothek | `%APPDATA%\Elapse` | `~/.local/share/elapse` oder der Ordner aus `ELAPSE_HOME` |

Vorschaukopien und Vorschaubilder kannst du jederzeit unter **Einstellungen → Leistung → Cache leeren** entfernen; Elapse baut sie bei Bedarf neu auf.
