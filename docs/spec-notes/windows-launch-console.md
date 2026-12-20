# Windows launch console (#4982)

- [documented] Windows sets up a console for console-subsystem programs before the
  application runs, unless the caller specifies a detached launch. Hiding the window
  after entry cannot prevent the OS from creating it. Windows-subsystem programs start
  without a console. [Microsoft /SUBSYSTEM](https://learn.microsoft.com/en-us/cpp/build/reference/subsystem-specify-subsystem),
  [AllocConsole](https://learn.microsoft.com/en-us/windows/console/allocconsole).
- [documented] A Windows-subsystem child can receive inherited standard handles at
  creation. Attaching to a console can replace standard handles. Allocation initializes
  the standard handles for the new console. [GetStdHandle](https://learn.microsoft.com/en-us/windows/console/getstdhandle),
  [AttachConsole](https://learn.microsoft.com/en-us/windows/console/attachconsole),
  [AllocConsole](https://learn.microsoft.com/en-us/windows/console/allocconsole).
- [documented] PowerShell can run a Windows-subsystem executable asynchronously at the
  end of a pipeline, including a standalone command with file redirection.
  [PowerShell native command processor](https://github.com/PowerShell/PowerShell/blob/master/src/System.Management.Automation/engine/NativeCommandProcessor.cs).
- [design] The release engine uses the Windows subsystem. Explorer and launcher starts
  leave the game without a console. The launcher uses its plain process spawn with the
  game mode arguments. When either output stream needs a terminal, the game
  tries the parent's console before printing help, version, errors or startup messages.
  A normal game run with `--console` also tries the parent and allocates a console if
  there is none. The flag is Windows-only and keeps the usual choice of game mode.
- [design] A run with both outputs redirected and no console request leaves its handles
  alone. If attaching or allocating is needed, the engine preserves redirected input and
  output handles individually, including pipes, files and NUL. The engine's run log is
  still written to the NVForever home's `logs/` directory.
