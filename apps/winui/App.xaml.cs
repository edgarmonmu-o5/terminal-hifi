using Microsoft.UI.Xaml;
using System;
using System.IO;

namespace TerminalHiFi;

public partial class App : Application
{
    private Window? window;
    static readonly bool smoke = Environment.GetEnvironmentVariable("THFI_WINUI_TEST") == "1";

    public App()
    {
        UnhandledException += (_, e) => Log(e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) => WriteLog(e.ExceptionObject.ToString()!);
        Trace("Aplicación");
        try
        {
            Resources = new ResourceDictionary();
            Resources.MergedDictionaries.Add(new XamlControlsResources());
            Trace("Recursos Fluent");
        }
        catch (Exception e) { Log(e); throw; }
    }

    internal static void Trace(string step)
    {
        if (smoke) WriteLog(step);
    }

    internal static void Log(Exception e) => WriteLog($"0x{e.HResult:X8} {e}");

    static void WriteLog(string message)
    {
        try
        {
            var dir = smoke ? Environment.GetEnvironmentVariable("THFI_HOME") : Path.GetTempPath();
            File.AppendAllText(Path.Combine(dir!, "terminal-hifi-startup.log"), message + Environment.NewLine);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        try
        {
            Trace("Ventana");
            window = new MainWindow();
            window.Activate();
            Trace("Activación");
        }
        catch (Exception e) { Log(e); throw; }
    }
}
