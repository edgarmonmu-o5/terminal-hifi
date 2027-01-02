using Microsoft.UI;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.Graphics.Canvas.UI.Xaml;
using System.Diagnostics;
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
    readonly string[] pages={"Inicio","Álbumes","Canciones","Géneros","Carpetas","Colecciones","Playlists","Cola","Historial","Audio y DSP"};
    readonly string[] icons={"\uE80F","\uE93C","\uE8D6","\uE8EC","\uE8B7","\uE8F1","\uE90B","\uE8FD","\uE81C","\uE9E9"};
    string[] navPages=Array.Empty<string>();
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
    static Color Ink(byte a,byte r,byte g,byte b)=>Color.FromArgb(a,r,g,b);
    static SolidColorBrush Brush(Color c)=>new(c);
    static readonly SemaphoreSlim workers=new(3);
    public MainWindow()
    {
        InitializeComponent();
        App.Trace("Diseño");
        // Activate Win2D through its C# projection in unpackaged builds.
        Wash=new CanvasControl();Mini=new CanvasControl();
        Wash.Draw+=DrawWash;Mini.Draw+=DrawMeters;
        BackdropHost.Children.Add(Wash);MeterHost.Children.Add(Mini);
        App.Trace("Win2D");
        hwnd=WindowNative.GetWindowHandle(this);
        AppWindow.Resize(new SizeInt32(1480,926));
        Core.Start(hwnd);
        App.Trace("Motor Rust");
        config=Core.Get("config");state=Core.Get("state");
        InitPalette();
        App.Trace("Tema");
        Root.ActualThemeChanged+=(_,_)=>Surface();
        WireShell();
        navPages=pages.Where(n=>n!="Cola"&&n!="Historial").ToArray();
        for(int i=0;i<navPages.Length;i++)
        {
            var row=Horizontal(13); row.Margin=new Thickness(1,7,0,7);
            row.Children.Add(new FontIcon{Glyph=icons[Array.IndexOf(pages,navPages[i])],FontSize=16});row.Children.Add(Label(navPages[i],14));
            Nav.Items.Add(row);
        }
        Nav.SelectionChanged+=(_,_)=>{if(!navSync&&Nav.SelectedIndex>=0)Go(navPages[Nav.SelectedIndex]);};
        Prefs.Click+=(_,_)=>Go("Configuración"); Palette.Click+=(_,_)=>Go("Paleta");
        Back.Click+=(_,_)=>Go(previous);Search.TextChanged+=(_,_)=>{if(!changingText)SearchChanged();};
        Search.KeyDown+=(_,e)=>{if(e.Key==Windows.System.VirtualKey.Enter){SubmitSearch();e.Handled=true;}};
        Root.AddHandler(UIElement.KeyDownEvent,new KeyEventHandler(Key),true);
        try { Root.AllowDrop=true; }
        catch(System.Runtime.InteropServices.COMException) { Warn("Arrastrar archivos no está disponible en esta sesión."); }
        Root.DragOver+=(_,e)=>{if(e.DataView.Contains(StandardDataFormats.StorageItems))e.AcceptedOperation=DataPackageOperation.Copy;};
        Root.Drop+=async (_,e)=>{if(!e.DataView.Contains(StandardDataFormats.StorageItems))return;try{var paths=(await e.DataView.GetStorageItemsAsync()).Select(i=>i.Path).ToArray();OpenPaths(paths,false);}catch(Exception ex){Warn(ex.Message);}};
        Prev.Click+=(_,_)=>Cmd("prev");Next.Click+=(_,_)=>Cmd("next");Play.Click+=(_,_)=>Run(new{op="toggle"});
        Stop.Click+=(_,_)=>Cmd("stop");Mute.Click+=(_,_)=>Run(new{op="mute"});
        Mix.Click+=(_,_)=>Shuffle();Loop.Click+=(_,_)=>Repeat();
        ExpandArt.Click+=(_,_)=>ExpandAlbum();
        Queue.Click+=(_,_)=>Go("Cola");Eq.Click+=(_,_)=>Go("Audio y DSP");
        Badge.Click+=(_,_)=>Signal();
        WireAlbum();
        SmallMute.Click+=(_,_)=>Run(new{op="mute"});
        BindVolume(Volume);
        BindVolume(NowVolume);
        BindVolume(SmallVolume);
        BindProgress(Progress);
        BindProgress(NowProgress);
        Root.SizeChanged+=(_,_)=>LayoutShell();
        Root.Loaded+=(_,_)=>{
            var args=Environment.GetCommandLineArgs().Skip(1).Where(p=>File.Exists(p)||Directory.Exists(p)).ToArray();
            if(args.Length>0)OpenPaths(args,false);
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
            await Shoot();
            File.WriteAllText(Path.Combine(home,"smoke.ok"),"ABI 1");
        }catch(Exception e){App.Log(e);}
        Close();
    }
    void BindVolume(Slider volume)
    {
        volume.AddHandler(UIElement.PointerPressedEvent,new PointerEventHandler((_,_)=>movingVolume=true),true);
        volume.AddHandler(UIElement.PointerCaptureLostEvent,new PointerEventHandler((_,_)=>movingVolume=false),true);
        volume.AddHandler(UIElement.PointerReleasedEvent,new PointerEventHandler((_,_)=>movingVolume=false),true);
        volume.AddHandler(UIElement.PointerCanceledEvent,new PointerEventHandler((_,_)=>movingVolume=false),true);
        volume.ValueChanged+=(_,e)=>{
            if(sync)return;
            volumeEdit=wall.Elapsed.TotalSeconds;
            sync=true;SmallVolume.Value=NowVolume.Value=Volume.Value=e.NewValue;sync=false;
            Percent.Text=$"{e.NewValue:0}%";
            Run(new{op="volume",value=e.NewValue/100});
        };
    }
    void BindProgress(Slider progress)
    {
        void SeekEnd(){
            if(!dragging)return;
            dragging=false;
            Seek(progress.Value);
        }
        progress.AddHandler(UIElement.PointerPressedEvent,new PointerEventHandler((_,_)=>dragging=true),true);
        progress.AddHandler(UIElement.PointerCaptureLostEvent,new PointerEventHandler((_,_)=>SeekEnd()),true);
        progress.AddHandler(UIElement.PointerReleasedEvent,new PointerEventHandler((_,_)=>SeekEnd()),true);
        progress.ValueChanged+=(_,e)=>{if(!sync&&!dragging)Seek(e.NewValue);};
    }
    void Seek(double seconds){lastSeek=wall.Elapsed.TotalSeconds;Run(new{op="seek",value=seconds});}
    void ExpandAlbum()=>Go(page=="Reproducción"?previous:"Reproducción");
    void Shuffle()=>Cmd("shuffle "+(state.S("shuffle") switch{"track"=>"album","album"=>"off",_=>"track"}));
    void Repeat()=>Cmd("repeat "+(state.S("repeat") switch{"one"=>"all","all"=>"off",_=>"one"}));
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
            {
                var slider=page=="Reproducción"?NowProgress:Progress;
                slider.Maximum=Math.Max(1,frame[69]);
                slider.Value=Math.Clamp(frame[68],0,slider.Maximum);
            }
            sync=false;
            if(cycle%6==0)RefreshDeck();
            if(frame[70]==2||cycle%6==0)
            {
                for(int i=0;i<64;i++){decay[i]=Math.Max(frame[70]==2?frame[i]:0,decay[i]-.025f);peak[i]=Math.Max(decay[i],peak[i]-.009f);}
                for(int i=0;i<2;i++)peak[64+i]=Math.Max(frame[70]==2?Level(frame[66+i]):0,peak[64+i]-.01f);
                if(Rail.Visibility==Visibility.Visible)Mini.Invalidate();
                if(page=="Reproducción"&&ShowSpectrum.IsChecked)spectrum?.Invalidate();
            }
            AnimatePalette();
            cycle=(cycle+1)%600;
        }catch(Exception e){sync=false;Warn(e.Message);}
    }
    void RefreshDeck()
    {
        state=Core.Get("state");
        string path=state.S("path");
        UpdateArtwork(path);
        if(state.S("entry")!=entry){entry=state.S("entry");lyricsKey="";if(page=="Cola")Go("Cola");}
        SetPalette(ColorsFor(state,frame[70]!=0));
        Song.Text=state.S("title");Artist.Text=string.Join("  ·  ",new[]{state.S("artist"),state.S("album")}.Where(x=>x.Length>0));
        Format.Text=state.S("format");Clock.Text=Core.Clock(frame[68]);Duration.Text=Core.Clock(frame[69]);
        Play.Content=frame[70]==2?"\uE769":"\uE768";Mute.Content=frame[72]==1?"\uE74F":"\uE767";
        SyncVolume();
        syncOutputControls?.Invoke();
        RefreshSide();
        string shuffle=state.S("shuffle"),repeat=state.S("repeat");
        Mix.Opacity=shuffle=="off"?.52:1;Loop.Opacity=repeat=="off"?.52:1;
        Mix.Content=shuffle=="album"?"\uE93C":"\uE8B1";Loop.Content=repeat=="one"?"\uE8ED":"\uE8EE";
        ToolTipService.SetToolTip(Mix,"Aleatorio · "+shuffle);ToolTipService.SetToolTip(Loop,"Repetir · "+repeat);
        Badge.Content=frame[73]==1?"●  BIT-PERFECT":state.B("bit")?"SIN VERIFICAR":"DSP 64";
        Badge.Foreground=frame[73]==1?Brush(dark?Colors.LightGreen:Colors.DarkGreen):Brush(dark?Colors.White:Colors.Black);
        if(scan&&frame[75]==0&&page is "Inicio" or "Canciones" or "Álbumes" or "Géneros" or "Carpetas")Go(page);
        scan=frame[75]!=0;Status.Text=wall.Elapsed.TotalSeconds<until?notice:scan?"Actualizando biblioteca…":state.S("status");
        if(page=="Reproducción")UpdateAlbum();
    }
    string albumKey="";
    int artworkVersion;
    void UpdateArtwork(string path){
        if(path==currentPath)return;
        currentPath=path;
        string key=state.I("albumId")>0?"#"+state.S("albumId"):
            state.S("album").Length>0?Path.GetDirectoryName(path)+"|"+state.S("album"):path;
        artworkVersion++;
        if(key==albumKey&&Cover.Source!=null)return;
        LoadArt(path,key,artworkVersion);
    }
    static void FadeCover(Image image,Image old,ImageSource? next){
        var previous=image.Source;
        if(previous==next)return;
        old.Source=previous;
        image.Source=next;
        var visual=ElementCompositionPreview.GetElementVisual(image);
        var fade=visual.Compositor.CreateScalarKeyFrameAnimation();
        fade.InsertKeyFrame(0,0);fade.InsertKeyFrame(1,1);
        fade.Duration=TimeSpan.FromMilliseconds(320);
        visual.StartAnimation("Opacity",fade);
        var under=ElementCompositionPreview.GetElementVisual(old);
        var exit=under.Compositor.CreateScalarKeyFrameAnimation();
        exit.InsertKeyFrame(0,1);exit.InsertKeyFrame(1,0);
        exit.Duration=fade.Duration;
        under.StartAnimation("Opacity",exit);
    }
    async void LoadArt(string path,string key,int version){
        BitmapImage? src=null;
        try{
            if(path.Length!=0){
                var value=await Core.Query(new{op="cover",text=path,large=true});
                if(closing||version!=artworkVersion)return;
                if(value.ValueKind==JsonValueKind.String){
                    using var file=File.OpenRead(value.GetString()!);
                    using var stream=file.AsRandomAccessStream();
                    src=new BitmapImage();
                    await src.SetSourceAsync(stream);
                }
            }
        }catch{src=null;}
        if(closing||version!=artworkVersion)return;
        albumKey=key;
        FadeCover(Cover,OldCover,src);
        if(page=="Reproducción")FadeCover(LargeArt,OldLarge,src);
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
        var ink=Accent.Color;
        float step=w/64,range=h-23;
        for(int i=0;i<64;i++){
            float size=Math.Max(1,step*.69f),x=i*step,y=range*(1-decay[i]);
            d.FillRectangle(x,y,size,Math.Max(1,range-y),ink);
            d.FillRectangle(x,range*(1-peak[i]),size,1.25f,dark?Colors.White:Accent.Color);
        }
        for(int i=0;i<2;i++){
            float y=h-15+i*9;d.FillRectangle(0,y,w,4,Ink(50,120,128,125));
            d.FillRectangle(0,y,w*(frame[70]==2?Level(frame[64+i]):0),4,ink);
            d.FillRectangle((w-2)*peak[64+i],y-1,2,6,peak[64+i]>.97f?Colors.OrangeRed:ink);
        }
    }
    static void Reveal(UIElement item)
    {
        var visual=ElementCompositionPreview.GetElementVisual(item);
        var fade=visual.Compositor.CreateScalarKeyFrameAnimation();fade.InsertKeyFrame(0,0);fade.InsertKeyFrame(1,1);
        fade.Duration=TimeSpan.FromMilliseconds(240);visual.StartAnimation("Opacity",fade);
    }
}
