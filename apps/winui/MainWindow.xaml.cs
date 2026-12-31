using Microsoft.UI;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.Graphics.Canvas.Brushes;
using Microsoft.Graphics.Canvas.UI.Xaml;
using System.Diagnostics;
using System.Numerics;
using Windows.ApplicationModel.DataTransfer;
using Color = Windows.UI.Color;
using Windows.Graphics;
using WinRT.Interop;
using System.IO;
using System.Threading;
namespace TerminalHiFi;

public sealed partial class MainWindow : Window
{
    readonly IntPtr hwnd;
    readonly float[] frame=new float[76], peak=new float[66], decay=new float[64];
    readonly Stopwatch wall=Stopwatch.StartNew();
    readonly DispatcherTimer timer=new(){Interval=TimeSpan.FromMilliseconds(1000.0/60)};
    readonly string[] pages={"Inicio","Álbumes","Artistas","Canciones","Géneros","Carpetas","Colecciones","Playlists","Cola","Historial","Audio y DSP"};
    readonly string[] icons={"\uE80F","\uE93C","\uE716","\uE8D6","\uE8EC","\uE8B7","\uE8F1","\uE90B","\uE8FD","\uE81C","\uE9E9"};
    JsonElement state,config;
    string page="",previous="Inicio",currentPath="",entry="",notice="";
    int generation,cycle;
    bool sync,dragging,closing,navSync,scan,changingText;
    double lastSeek,until;
    readonly CanvasControl Mini,Wash;
    CanvasControl? spectrum;
    Task openingPage=Task.CompletedTask;
    readonly bool testing=Environment.GetCommandLineArgs().Contains("--smoke-test") &&
        Environment.GetEnvironmentVariable("THFI_WINUI_TEST")=="1";
    Vector3 tint=new(37,160,146),target=new(37,160,146);
    bool dark=>Root.ActualTheme==ElementTheme.Dark;
    static Color Ink(byte a,byte r,byte g,byte b)=>Color.FromArgb(a,r,g,b);
    static SolidColorBrush Brush(Color c)=>new(c);
    static readonly Color Mint=Color.FromArgb(255,106,218,186);
    static readonly Color Teal=Color.FromArgb(255,0,109,92);
    SolidColorBrush Accent=>Brush(dark?Mint:Teal);
    static readonly SemaphoreSlim workers=new(3);
    public MainWindow()
    {
        Title="Terminal Hi-Fi";
        LoadLayout();
        App.Trace("Diseño");
        // Activate Win2D through its C# projection in unpackaged builds.
        Wash=new CanvasControl();Mini=new CanvasControl();
        Wash.Draw+=DrawWash;Mini.Draw+=DrawMeters;
        BackdropHost.Children.Add(Wash);MeterHost.Children.Add(Mini);
        App.Trace("Win2D");
        hwnd=WindowNative.GetWindowHandle(this);
        AppWindow.Resize(new SizeInt32(1240,820));
        Core.Start(hwnd);
        App.Trace("Motor Rust");
        config=Core.Get("config");state=Core.Get("state");
        ApplyTheme();
        App.Trace("Tema");
        Root.ActualThemeChanged+=(_,_)=>Surface();
        for(int i=0;i<pages.Length;i++)
        {
            var row=Horizontal(13); row.Margin=new Thickness(1,7,0,7);
            row.Children.Add(new FontIcon{Glyph=icons[i],FontSize=16});row.Children.Add(Label(pages[i],14));
            Nav.Items.Add(row);
        }
        Nav.SelectionChanged+=(_,_)=>{if(!navSync&&Nav.SelectedIndex>=0)Go(pages[Nav.SelectedIndex]);};
        Prefs.Click+=(_,_)=>Go("Configuración"); Palette.Click+=(_,_)=>Go("Paleta");
        Back.Click+=(_,_)=>Go(previous);Search.TextChanged+=(_,_)=>{if(!changingText)SearchChanged();};
        Search.KeyDown+=(_,e)=>{if(e.Key==Windows.System.VirtualKey.Enter){SubmitSearch();e.Handled=true;}};
        Root.AddHandler(UIElement.KeyDownEvent,new KeyEventHandler(Key),true);
        try { Root.AllowDrop=true; }
        catch(System.Runtime.InteropServices.COMException) { Warn("Arrastrar archivos no está disponible en esta sesión."); }
        Root.DragOver+=(_,e)=>{if(e.DataView.Contains(StandardDataFormats.StorageItems))e.AcceptedOperation=DataPackageOperation.Copy;};
        Root.Drop+=async (_,e)=>{if(!e.DataView.Contains(StandardDataFormats.StorageItems))return;try{var paths=(await e.DataView.GetStorageItemsAsync()).Select(i=>i.Path).ToArray();Run(new{op="open",paths});}catch(Exception ex){Warn(ex.Message);}};
        Prev.Click+=(_,_)=>Cmd("prev");Next.Click+=(_,_)=>Cmd("next");Play.Click+=(_,_)=>Run(new{op="toggle"});
        Stop.Click+=(_,_)=>Cmd("stop");Mute.Click+=(_,_)=>Run(new{op="mute"});
        Mix.Click+=(_,_)=>Shuffle();Loop.Click+=(_,_)=>Repeat();
        ExpandArt.Click+=(_,_)=>ExpandAlbum();Expand.Click+=(_,_)=>ExpandAlbum();
        Queue.Click+=(_,_)=>Go("Cola");Words.Click+=(_,_)=>Go("Reproducción");Eq.Click+=(_,_)=>Go("Audio y DSP");
        Badge.Click+=(_,_)=>Signal();
        Volume.ValueChanged+=(_,e)=>{if(!sync)Run(new{op="volume",value=e.NewValue/100});};
        Progress.AddHandler(UIElement.PointerPressedEvent,new PointerEventHandler((_,_)=>dragging=true),true);
        Progress.AddHandler(UIElement.PointerCaptureLostEvent,new PointerEventHandler((_,_)=>SeekEnd()),true);
        Progress.AddHandler(UIElement.PointerReleasedEvent,new PointerEventHandler((_,_)=>SeekEnd()),true);
        Progress.ValueChanged+=(_,e)=>{if(!sync&&!dragging)Seek(e.NewValue);};
        Root.SizeChanged+=(_,e)=>{if(page!="Reproducción")Sidebar(e.NewSize.Width>=940);Search.Width=e.NewSize.Width<900?155:238;ExpandArt.Visibility=e.NewSize.Width<760?Visibility.Collapsed:Visibility.Visible;};
        Root.Loaded+=(_,_)=>{
            var args=Environment.GetCommandLineArgs().Skip(1).Where(p=>File.Exists(p)||Directory.Exists(p)).ToArray();
            if(args.Length>0)Run(new{op="open",paths=args});
            App.Trace("Inicio");
            Go("Inicio");timer.Start();
            if(testing)Smoke();
        };
        timer.Tick+=(_,_)=>Tick();
        Closed+=(_,_)=>{closing=true;generation++;timer.Stop();Mini.RemoveFromVisualTree();Wash.RemoveFromVisualTree();spectrum?.RemoveFromVisualTree();Native.thfi_close();};
    }
    async void Smoke()
    {
        try{
            var home=Environment.GetEnvironmentVariable("THFI_HOME")!;
            var music=Directory.CreateDirectory(Path.Combine(home,"Música")).FullName;
            Core.Cmd("root "+music);
            Core.Cmd("mkdir "+Path.Combine(music,"Prueba 01"));
            Core.Cmd("new Prueba");
            Core.Cmd("new-collection Colección");
            if(!Directory.Exists(Path.Combine(music,"Prueba 01"))||
                (await Core.Query(new{op="lists"})).GetArrayLength()!=1||
                (await Core.Query(new{op="collections"})).GetArrayLength()!=1)
                throw new InvalidOperationException("Error de organización");
            foreach(var name in pages.Concat(new[]{"Configuración","Ayuda","Reproducción","Paleta"})){
                App.Trace(name);Go(name);await openingPage;await Task.Delay(220);
                if(!Core.Poll(frame))throw new InvalidOperationException("Telemetría");
            }
            File.WriteAllText(Path.Combine(home,"smoke.ok"),"ABI 1");
        }catch(Exception e){App.Log(e);}
        Close();
    }
    void SeekEnd(){if(!dragging)return;dragging=false;Seek(Progress.Value);}
    void Seek(double seconds){lastSeek=wall.Elapsed.TotalSeconds;Run(new{op="seek",value=seconds});}
    void Sidebar(bool show){Pane.Width=new GridLength(show?206:0);Rail.Visibility=show?Visibility.Visible:Visibility.Collapsed;}
    void ExpandAlbum()=>Go(page=="Reproducción"?previous:"Reproducción");
    void Shuffle()=>Cmd("shuffle "+(state.S("shuffle") switch{"track"=>"album","album"=>"off",_=>"track"}));
    void Repeat()=>Cmd("repeat "+(state.S("repeat") switch{"one"=>"all","all"=>"off",_=>"one"}));
    void ApplyTheme()
    {
        Root.RequestedTheme=config.S("theme") switch{"dark"=>ElementTheme.Dark,"light"=>ElementTheme.Light,_=>ElementTheme.Default};
        SystemBackdrop=config.S("material")=="acrylic"?new DesktopAcrylicBackdrop():new MicaBackdrop();
        Surface();
    }
    void Surface()
    {
        var alpha=(byte)(208-152*config.GetProperty("transparency").GetDouble());
        Panel.Background=Brush(dark?Ink(alpha,28,32,37):Ink(alpha,255,255,255));
        Deck.Background=Brush(dark?Ink((byte)(alpha+40),20,24,29):Ink((byte)(alpha+40),255,255,255));
        Wash.Invalidate();
    }
    void Warn(string message){notice=message;until=wall.Elapsed.TotalSeconds+5;Status.Text=message;}
    bool Run(object request)
    {
        try{Core.Call(request);cycle=0;return true;}
        catch(Exception e){Warn(e.Message);return false;}
    }
    bool Cmd(string command)=>Run(new{op="command",text=command});
    void Tick()
    {
        if(closing||!Core.Poll(frame))return;
        try
        {
            sync=true;
            if(!dragging&&wall.Elapsed.TotalSeconds-lastSeek>.35)
            {Progress.Maximum=Math.Max(1,frame[69]);Progress.Value=Math.Clamp(frame[68],0,Progress.Maximum);}
            sync=false;
            if(cycle%6==0)RefreshDeck();
            if(frame[70]==2||cycle%6==0)
            {
                for(int i=0;i<64;i++){decay[i]=Math.Max(frame[70]==2?frame[i]:0,decay[i]-.025f);peak[i]=Math.Max(decay[i],peak[i]-.009f);}
                for(int i=0;i<2;i++)peak[64+i]=Math.Max(frame[70]==2?Level(frame[66+i]):0,peak[64+i]-.01f);
                if(Rail.Visibility==Visibility.Visible)Mini.Invalidate();spectrum?.Invalidate();
            }
            if(cycle%3==0){tint=Vector3.Lerp(tint,target,.075f);Wash.Invalidate();}
            cycle=(cycle+1)%600;
        }catch(Exception e){sync=false;Warn(e.Message);}
    }
    void RefreshDeck()
    {
        state=Core.Get("state");
        string path=state.S("path");
        if(path!=currentPath){currentPath=path;Cover.Source=null;LoadArt(path);}
        if(state.S("entry")!=entry){entry=state.S("entry");lyricsKey="";if(page=="Cola")Go("Cola");}
        if(state.GetProperty("tint").ValueKind==JsonValueKind.Array){
            var t=state.GetProperty("tint");target=new(t[0].GetSingle(),t[1].GetSingle(),t[2].GetSingle());
            if(target.Length()<85)target+=new Vector3(30,62,65);
        }
        Song.Text=state.S("title");Artist.Text=string.Join("  ·  ",new[]{state.S("artist"),state.S("album")}.Where(x=>x.Length>0));
        Format.Text=state.S("format");Clock.Text=Core.Clock(frame[68]);Duration.Text=Core.Clock(frame[69]);
        Play.Content=frame[70]==2?"\uE769":"\uE768";Mute.Content=frame[72]==1?"\uE74F":"\uE767";
        sync=true;Volume.Value=frame[71]*100;sync=false;
        ToolTipService.SetToolTip(Volume,state.S("volumeMode"));
        string shuffle=state.S("shuffle"),repeat=state.S("repeat");
        Mix.Opacity=shuffle=="off"?.52:1;Loop.Opacity=repeat=="off"?.52:1;
        Mix.Content=shuffle=="album"?"\uE93C":"\uE8B1";Loop.Content=repeat=="one"?"\uE8ED":"\uE8EE";
        ToolTipService.SetToolTip(Mix,"Aleatorio · "+shuffle);ToolTipService.SetToolTip(Loop,"Repetir · "+repeat);
        Badge.Content=frame[73]==1?"●  BIT-PERFECT":state.B("bit")?"SIN VERIFICAR":"DSP 64";
        Badge.Foreground=frame[73]==1?Accent:Brush(dark?Colors.White:Colors.Black);
        if(scan&&frame[75]==0&&page is "Inicio" or "Canciones" or "Álbumes" or "Artistas" or "Géneros" or "Carpetas")Go(page);
        scan=frame[75]!=0;Status.Text=wall.Elapsed.TotalSeconds<until?notice:scan?"Actualizando biblioteca…":state.S("status");
        if(page=="Reproducción")UpdateLyrics();
    }
    async void LoadArt(string path)
    {
        if(path=="")return;
        var src=await Art(path,true);
        if(!closing&&path==currentPath)Cover.Source=src;
    }
    async Task<BitmapImage?> Art(string text,bool large=false)
    {
        await workers.WaitAsync();
        try
        {
            if(closing)return null;
            var value=await Core.Query(new{op="cover",text,large});
            return value.ValueKind==JsonValueKind.String?new BitmapImage(new Uri(value.GetString()!)):null;
        }catch{return null;}finally{workers.Release();}
    }
    static float Level(float db)=>Math.Clamp((db+60)/60,0,1);
    void DrawMeters(CanvasControl sender,CanvasDrawEventArgs args)
    {
        var d=args.DrawingSession;float w=(float)sender.ActualWidth,h=(float)sender.ActualHeight;
        if(w<64||h<36)return;
        var ink=dark?Mint:Teal;
        float step=w/64,range=h-23;
        for(int i=0;i<64;i++){
            float size=Math.Max(1,step*.69f),x=i*step,y=range*(1-decay[i]);
            d.FillRectangle(x,y,size,Math.Max(1,range-y),ink);
            d.FillRectangle(x,range*(1-peak[i]),size,1.25f,dark?Colors.Wheat:Colors.DarkGoldenrod);
        }
        for(int i=0;i<2;i++){
            float y=h-15+i*9;d.FillRectangle(0,y,w,4,Ink(50,120,128,125));
            d.FillRectangle(0,y,w*(frame[70]==2?Level(frame[64+i]):0),4,ink);
            d.FillRectangle((w-2)*peak[64+i],y-1,2,6,peak[64+i]>.97f?Colors.OrangeRed:ink);
        }
    }
    void DrawWash(CanvasControl sender,CanvasDrawEventArgs args)
    {
        var d=args.DrawingSession;float w=(float)sender.ActualWidth,h=(float)sender.ActualHeight;
        if(w<=0||h<=0)return;
        float phase=(float)(wall.Elapsed.TotalSeconds*.12);
        for(int i=0;i<2;i++){
            var v=i==0?tint:new Vector3(tint.Z,tint.X,tint.Y);
            var col=Ink((byte)(page=="Reproducción"?156:82),(byte)v.X,(byte)v.Y,(byte)v.Z);
            using var glow=new CanvasRadialGradientBrush(sender,col,Ink(0,col.R,col.G,col.B)){
                Center=new Vector2(w*(.24f+i*.56f+.13f*MathF.Sin(phase+i)),h*(.25f+i*.37f+.2f*MathF.Cos(phase))),RadiusX=w*.66f,RadiusY=h*.86f};
            d.FillRectangle(0,0,w,h,glow);
        }
    }
    static void Reveal(UIElement item)
    {
        var visual=ElementCompositionPreview.GetElementVisual(item);
        var fade=visual.Compositor.CreateScalarKeyFrameAnimation();fade.InsertKeyFrame(0,0);fade.InsertKeyFrame(1,1);
        fade.Duration=TimeSpan.FromMilliseconds(240);visual.StartAnimation("Opacity",fade);
    }
}
