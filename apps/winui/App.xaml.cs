using Microsoft.UI.Xaml;
using System;
using System.IO;
namespace TerminalHiFi;

public partial class App : Application
{
    private Window? window;
    public App()
    {
        InitializeComponent();
        UnhandledException += (_, e) => Log(e.Exception);
    }
    internal static void Log(Exception e)
    {
        try { File.WriteAllText(Path.Combine(Path.GetTempPath(),"terminal-hifi-startup.log"),e.ToString()); }
        catch (IOException) {}
    }
    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        try { window = new MainWindow(); window.Activate(); }
        catch(Exception e) { Log(e); throw; }
    }
}
