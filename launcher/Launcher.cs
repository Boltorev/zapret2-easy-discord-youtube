// Zapret2 Easy — один EXE: интерфейс и движок внутри.
//
// Пользователь скачивает только этот файл: при первом запуске он распаковывает
// встроенный payload (bin, lua, lists, presets, fake, core) в
// %LOCALAPPDATA%\Zapret2Easy\app и запускает оттуда графический интерфейс.
//
// Если рядом с exe лежит папка core (portable-сборка), payload не нужен —
// приложение работает прямо из своей папки.
//
// При обновлении версии payload пересобирается: пользовательские списки
// (*-user.txt) и настройки переносятся в новую версию автоматически.

using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Threading;
using System.Windows.Forms;

internal static class Launcher
{
    private const string PayloadZip = "payload.zip";
    private const string PayloadVersion = "payload.version";
        private const string PayloadStamp = "payload.stamp";
    private const string AppDirName = "Zapret2Easy";
    private const string ServiceName = "zapret2easy";

    private static string _logPath;
    private static bool _silent;

    [STAThread]
    private static int Main(string[] args)
    {
        string exeDir = AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\', '/');
        _silent = HasArg(args, "-SelfTest") || HasArg(args, "-SelfTestShot") || HasArg(args, "-Silent");

        string dataRoot = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), AppDirName);
        try { Directory.CreateDirectory(dataRoot); } catch { }
        _logPath = Path.Combine(dataRoot, "launcher.log");
        Log("---");
        Log("старт, exe: " + exeDir + (_silent ? " (тихий режим)" : string.Empty));

        // portable: рядом лежит core\Gui.ps1 — работаем из этой папки
        string portableGui = Path.Combine(exeDir, "core\\Gui.ps1");
        string appRoot;
        if (File.Exists(portableGui))
        {
            appRoot = exeDir;
            Log("portable-режим: " + appRoot);
        }
        else
        {
            try
            {
                appRoot = EnsurePayload(dataRoot);
            }
            catch (Exception ex)
            {
                Log("ОШИБКА распаковки: " + ex);
                ShowBox("Не удалось подготовить программу: " + ex.Message, MessageBoxIcon.Error);
                return 3;
            }
        }

        string guiPath = Path.Combine(appRoot, "core\\Gui.ps1");
        if (!File.Exists(guiPath))
        {
            Log("ОШИБКА: не найден " + guiPath);
            ShowBox("В сборке нет core\\Gui.ps1.", MessageBoxIcon.Error);
            return 2;
        }

        var sb = new System.Text.StringBuilder();
        sb.Append("-NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File ");
        sb.Append(Quote(guiPath));
        if (args != null)
        {
            foreach (string a in args)
            {
                sb.Append(' ');
                sb.Append(Quote(a));
            }
        }
        Log("команда: powershell.exe " + sb);

        var psi = new ProcessStartInfo("powershell.exe", sb.ToString());
        psi.UseShellExecute = false;
        psi.CreateNoWindow = true;
        psi.WorkingDirectory = appRoot;

        try
        {
            using (Process p = Process.Start(psi))
            {
                if (p == null)
                {
                    Log("ОШИБКА: Process.Start вернул null");
                    return 1;
                }
                Log("интерфейс запущен, PID=" + p.Id);
                p.WaitForExit();
                Log("интерфейс завершился, код=" + p.ExitCode);
                if (p.ExitCode != 0)
                {
                    ShowBox("Интерфейс завершился с кодом " + p.ExitCode + "." + Environment.NewLine +
                            "Подробности: " + Path.Combine(appRoot, "logs\\zapret-easy.log"),
                            MessageBoxIcon.Warning);
                }
                return p.ExitCode;
            }
        }
        catch (Exception ex)
        {
            Log("ИСКЛЮЧЕНИЕ запуска: " + ex);
            ShowBox("Не удалось запустить интерфейс: " + ex.Message, MessageBoxIcon.Error);
            return 1;
        }
    }

    // ---------------------------------------------------------------- payload

    private static string EnsurePayload(string dataRoot)
    {
        string appDir = Path.Combine(dataRoot, "app");
        string versionFile = Path.Combine(appDir, ".version");
        string stampFile = Path.Combine(appDir, ".stamp");
        string wanted = ReadEmbeddedText(PayloadVersion).Trim();
        string wantedStamp = ReadEmbeddedText(PayloadStamp).Trim();
        string guiPath = Path.Combine(appDir, "core\\Gui.ps1");

        // Сравниваем отпечаток содержимого, а не только номер версии:
        // иначе пересобранный EXE с тем же номером не обновит файлы.
        if (File.Exists(guiPath) && File.Exists(versionFile) && File.Exists(stampFile))
        {
            string have = "";
            string haveStamp = "";
            try { have = File.ReadAllText(versionFile).Trim(); } catch { }
            try { haveStamp = File.ReadAllText(stampFile).Trim(); } catch { }
            if (have == wanted && (wantedStamp == "" || haveStamp == wantedStamp))
            {
                Log("payload актуален: " + wanted);
                return appDir;
            }
            Log("payload обновится: " + have + " -> " + wanted);
        }

        using (var mutex = new Mutex(false, @"Local\Zapret2EasySetup"))
        {
            bool owned = false;
            try { owned = mutex.WaitOne(TimeSpan.FromSeconds(60)); }
            catch (AbandonedMutexException) { owned = true; }

            try
            {
                // другой экземпляр мог уже всё сделать, пока ждали
                if (File.Exists(versionFile))
                {
                    string have = "";
                    string haveStamp = "";
                    try { have = File.ReadAllText(versionFile).Trim(); } catch { }
                    try { haveStamp = File.ReadAllText(stampFile).Trim(); } catch { }
                    if (have == wanted && (wantedStamp == "" || haveStamp == wantedStamp) && File.Exists(guiPath)) { return appDir; }
                }
                ExtractPayload(dataRoot, appDir, wanted);
            }
            finally
            {
                if (owned) { try { mutex.ReleaseMutex(); } catch { } }
            }
        }
        return appDir;
    }

    private static void ExtractPayload(string dataRoot, string appDir, string wanted)
    {
        Log("распаковка payload " + wanted + " в " + appDir);

        string tmpDir = Path.Combine(dataRoot, "app.new");
        string oldDir = Path.Combine(dataRoot, "app.old");
        SafeDelete(tmpDir);
        SafeDelete(oldDir);

        // Службой управляет только интерфейс: в лаунчере не должно быть

        using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(PayloadZip))
        {
            if (stream == null) { throw new InvalidOperationException("в exe нет встроенного payload"); }
            using (var zip = new ZipArchive(stream, ZipArchiveMode.Read))
            {
                Directory.CreateDirectory(tmpDir);
                int count = 0;
                foreach (ZipArchiveEntry entry in zip.Entries)
                {
                    string name = entry.FullName.Replace('/', '\\');
                    if (name.EndsWith("\\")) { continue; }
                    string dest = Path.Combine(tmpDir, name);
                    string dir = Path.GetDirectoryName(dest);
                    if (!string.IsNullOrEmpty(dir)) { Directory.CreateDirectory(dir); }
                    entry.ExtractToFile(dest, true);
                    count++;
                }
                Log("распаковано файлов: " + count);
            }
        }
        File.WriteAllText(Path.Combine(tmpDir, ".version"), wanted);
        try { File.WriteAllText(Path.Combine(tmpDir, ".stamp"), ReadEmbeddedText(PayloadStamp).Trim()); } catch { }

        // пользовательские данные из прошлой версии
        if (Directory.Exists(appDir))
        {
            MigrateUserData(appDir, tmpDir);
            // (папку меняем без остановки службы)
            try
            {
                Directory.Move(appDir, oldDir);
            }
            catch (Exception ex)
            {
                // файлы заняты (служба не успела остановиться) — подождём и повторим
                Log("перенос старой папки не удался: " + ex.Message + ", жду 2 с");
                // (папку меняем без остановки службы)
                Thread.Sleep(2000);
                try { Directory.Move(appDir, oldDir); }
                catch (Exception ex2)
                {
                    Log("второй раз не удался: " + ex2.Message + " — работаю из app.new");

                    return;
                }
            }
        }

        try
        {
            Directory.Move(tmpDir, appDir);
            Log("payload установлен в " + appDir);
        }
        catch (Exception ex)
        {
            Log("не удалось переименовать app.new: " + ex.Message);
            throw;
        }

        SafeDelete(oldDir);


    }

    // Пользовательские файлы, которые нельзя терять при обновлении.
    private static void MigrateUserData(string from, string to)
    {
        string[] files = new string[]
        {
            "lists\\list-general-user.txt",
            "lists\\list-exclude-user.txt",
            "lists\\ipset-exclude-user.txt",
            "easy.settings.json",
        };
        foreach (string rel in files)
        {
            string src = Path.Combine(from, rel);
            string dst = Path.Combine(to, rel);
            try
            {
                if (File.Exists(src))
                {
                    string dir = Path.GetDirectoryName(dst);
                    if (!string.IsNullOrEmpty(dir)) { Directory.CreateDirectory(dir); }
                    File.Copy(src, dst, true);
                    Log("перенесён пользовательский файл: " + rel);
                }
            }
            catch (Exception ex)
            {
                Log("не удалось перенести " + rel + ": " + ex.Message);
            }
        }
    }

    private static string ReadEmbeddedText(string resourceName)
    {
        using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(resourceName))
        {
            if (stream == null) { return ""; }
            using (var reader = new StreamReader(stream))
            {
                return reader.ReadToEnd();
            }
        }
    }

    private static string RunHidden(string file, string arguments, int timeoutMs)
    {
        try
        {
            var psi = new ProcessStartInfo(file, arguments);
            psi.UseShellExecute = false;
            psi.CreateNoWindow = true;
            psi.RedirectStandardOutput = true;
            psi.RedirectStandardError = true;
            using (Process p = Process.Start(psi))
            {
                string output = p.StandardOutput.ReadToEnd() + p.StandardError.ReadToEnd();
                p.WaitForExit(timeoutMs);
                return output;
            }
        }
        catch (Exception ex)
        {
            Log("команда не выполнена (" + file + " " + arguments + "): " + ex.Message);
            return null;
        }
    }

    private static void SafeDelete(string dir)
    {
        try
        {
            if (Directory.Exists(dir)) { Directory.Delete(dir, true); }
        }
        catch (Exception ex)
        {
            Log("не удалось удалить " + dir + ": " + ex.Message);
        }
    }

    // ------------------------------------------------------------------- misc

    private static bool HasArg(string[] args, string name)
    {
        if (args == null) { return false; }
        foreach (string a in args)
        {
            if (string.Equals(a, name, StringComparison.OrdinalIgnoreCase)) { return true; }
        }
        return false;
    }

    private static void Log(string message)
    {
        string line = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.fff") + " [launcher] " + message + Environment.NewLine;
        // Пишем в несколько мест: если %LOCALAPPDATA% недоступен, лог окажется
        // рядом с exe или во временной папке — иначе диагностировать нечем.
        string[] candidates = new string[]
        {
            _logPath,
            Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "launcher-fallback.log"),
            Path.Combine(Path.GetTempPath(), "zapret2easy-launcher.log"),
        };
        foreach (string path in candidates)
        {
            try
            {
                string dir = Path.GetDirectoryName(path);
                if (!string.IsNullOrEmpty(dir) && !Directory.Exists(dir)) { Directory.CreateDirectory(dir); }
                File.AppendAllText(path, line);
            }
            catch { }
        }
    }

    private static void ShowBox(string text, MessageBoxIcon icon)
    {
        Log("диалог: " + text.Replace(Environment.NewLine, " "));
        if (_silent) { return; }
        try { MessageBox.Show(text, "Запрет2 Easy", MessageBoxButtons.OK, icon); } catch { }
    }

    private static string Quote(string value)
    {
        if (value == null) { return "\"\""; }
        if (value.Length > 0 && value.IndexOf(' ') < 0 && value.IndexOf('"') < 0 && value.IndexOf('\t') < 0)
        {
            return value;
        }
        return "\"" + value.Replace("\"", "\\\"") + "\"";
    }
}