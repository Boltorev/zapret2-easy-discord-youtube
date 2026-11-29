// Тонкий лаунчер Zapret2 Easy.
//
// Задача одна: запустить графический интерфейс (core\Gui.ps1), который лежит
// рядом. Ничего не распаковывает, не пишет в AppData, не трогает службы —
// именно эти действия и вызывали ложные срабатывания антивирусов
// (эвристика видит в них поведение дроппера).
//
// Сборка: см. build-lite.ps1

using System;
using System.Diagnostics;
using System.IO;
using System.Windows.Forms;

internal static class LauncherLite
{
    private const string GuiRelative = @"core\Gui.ps1";

    [STAThread]
    private static int Main(string[] args)
    {
        string exeDir = AppDomain.CurrentDomain.BaseDirectory;
        string gui = Path.Combine(exeDir, GuiRelative);

        if (!File.Exists(gui))
        {
            MessageBox.Show(
                "Не найден core\\Gui.ps1.\r\n\r\n" +
                "Распакуйте архив целиком в одну папку (не по одному файлу) " +
                "и запустите этот файл оттуда.\r\n\r\n" +
                "Ожидался путь:\r\n" + gui,
                "Zapret2 Easy",
                MessageBoxButtons.OK,
                MessageBoxIcon.Warning);
            return 2;
        }

        string arguments = "-NoProfile -STA -ExecutionPolicy Bypass -File \"" + gui + "\"";
        if (args != null && args.Length > 0)
        {
            for (int i = 0; i < args.Length; i++)
            {
                arguments += " \"" + args[i].Replace("\"", "\\\"") + "\"";
            }
        }

        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = "powershell.exe",
                Arguments = arguments,
                UseShellExecute = false,
                CreateNoWindow = false,
                WorkingDirectory = exeDir,
            };

            using (Process p = Process.Start(psi))
            {
                if (p == null) { return 3; }
                // с аргументами (служебные прогоны) — ждём код возврата,
                // без аргументов просто отпускаем процесс работать
                if (args != null && args.Length > 0)
                {
                    p.WaitForExit();
                    return p.ExitCode;
                }
            }
            return 0;
        }
        catch (Exception ex)
        {
            MessageBox.Show("Не удалось запустить интерфейс:\r\n" + ex.Message,
                "Zapret2 Easy", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 4;
        }
    }
}
