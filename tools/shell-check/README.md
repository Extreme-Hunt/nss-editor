# Shell check

Shows small menus in the real Nilesoft Shell and photographs them, to check the editor's preview. It only runs in a
Hyper-V virtual machine: it restarts Explorer and replaces Shell's `shell.nss` while it runs.

1. Make a checkpoint of the VM and start it.
2. In the VM, install [Nilesoft Shell](https://nilesoft.org/download) 1.9.18.
3. Copy this folder into the VM.
4. In the VM, open PowerShell with **Run as administrator** in the folder and run one menu first:

   ```
   powershell -ExecutionPolicy Bypass -File run.ps1 -Only no-pos
   ```

   Don't touch the mouse or keyboard meanwhile. If the picture shows a menu with "control" in it, run all of them by
   leaving out `-Only no-pos`. That takes about five minutes.
5. The results are in `shell-check-results.zip` on the VM's desktop. Each run replaces it.

To try the editor's installer, open PowerShell normally (not as administrator):

```
powershell -ExecutionPolicy Bypass -File run.ps1 -Installer nss-editor-0.1.0-windows-x64.msi
```

Each folder in `cases` is one question. `crates/nss-preview/tests/real_shell.rs` checks the same menus in the preview.
