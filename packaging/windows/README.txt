NSS Editor
==========

An editor for the right-click menu of Nilesoft Shell (https://nilesoft.org).
Needs Windows 10 (1809 or later) or 11, x64, and Nilesoft Shell to use the
result.

Start nss-editor.exe; nothing needs to be installed. Then choose "Start from
Shell's current menu..." to copy the menu you have now into a folder of your
own: Shell keeps its files until you choose Apply. If Shell already uses a
project of yours, open the "Active project" instead. Or make a new project.

Windows SmartScreen may warn, because the app is not signed. Smart App Control,
where it is on, blocks unsigned apps without a way on.

To remove the app, delete this folder. Its settings are in
%APPDATA%\nss-editor. %LOCALAPPDATA%\nss-editor holds unsaved text after a
crash and, in "backups", the files that Apply moved out of Shell's folder:
keep those if you may want your earlier config back.

Help, news and problems: https://github.com/Extreme-Hunt/nss-editor

MIT or Apache-2.0, at your option: LICENSE-MIT, LICENSE-APACHE.
THIRD-PARTY.md and the "licences" folder list what the app contains of others.
Not affiliated with Nilesoft.
