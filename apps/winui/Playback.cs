using Microsoft.Graphics.Canvas.UI.Xaml;
using Windows.System;
using Microsoft.UI;
using Microsoft.UI.Xaml.Controls.Primitives;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    string lyricsKey="";
    int activeLine=-1;
    string[] lines=Array.Empty<string>();
    async Task Home(int rev)
    {
        Tool("+ Carpeta de música",AddRoot);Tool("Abrir archivos",()=>Go("Explorador"));
        Tool("Colecciones",()=>Go("Colecciones"));Tool("Playlists",()=>Go("Playlists"));
        var data=await Core.Query(new{op="stats"});if(generation!=rev)return;
        var sheet=Sheet();var metrics=Horizontal(38);
        void Metric(string title,string value){
            var col=Stack(1);col.Children.Add(Label(title,13));
            var num=Label(value,28,true);num.Foreground=Accent;col.Children.Add(num);metrics.Children.Add(col);
        }
        Metric("Días con música",data.S("active_days"));Metric("Racha actual",data.S("streak")+" días");
        var total=TimeSpan.FromMilliseconds(data.GetProperty("total_ms").GetDouble());Metric("Tiempo total",$"{(int)total.TotalHours} h {total.Minutes} min");
        var chart=Horizontal(7);var days=data.GetProperty("days").EnumerateArray().ToDictionary(x=>x.S("day"));
        double max=Math.Max(1,days.Values.Take(30).Select(d=>d.GetProperty("ms").GetDouble()).DefaultIfEmpty().Max());
        for(int i=29;i>=0;i--){
            var date=DateTime.Now.Date.AddDays(-i);string key=date.ToString("yyyy-MM-dd",System.Globalization.CultureInfo.InvariantCulture);
            double ms=days.TryGetValue(key,out var day)?day.GetProperty("ms").GetDouble():0;
            var column=new Grid{Height=98,Width=15,Background=Brush(Ink(15,128,128,128)),CornerRadius=new CornerRadius(5)};
            column.Children.Add(new Border{Height=Math.Max(3,ms/max*98),VerticalAlignment=VerticalAlignment.Bottom,Background=Accent,Opacity=ms>0?1:.2,CornerRadius=new CornerRadius(5)});
            ToolTipService.SetToolTip(column,$"{key} · {Core.Clock(ms/1000)} · {day.I("tracks")} pistas");chart.Children.Add(column);
        }
        var graph=new ScrollViewer{Content=chart,HorizontalScrollMode=ScrollMode.Enabled,HorizontalScrollBarVisibility=ScrollBarVisibility.Auto,VerticalScrollMode=ScrollMode.Disabled};
        Section(sheet,"Tu actividad · últimos 30 días",metrics,graph,ButtonFor("Ver todos los días",()=>Go("Actividad")));
        var recent=Stack(5);
        foreach(var x in Core.Get("history").EnumerateArray().Reverse().Take(6)){
            var b=ButtonFor("▷    "+x.S("display_label"),()=>Replay(x));b.HorizontalAlignment=HorizontalAlignment.Stretch;b.HorizontalContentAlignment=HorizontalAlignment.Left;recent.Children.Add(b);
        }
        if(recent.Children.Count==0)recent.Children.Add(Label("Tu historial aparecerá al terminar la primera pista."));
        Section(sheet,"Escuchado recientemente",recent);
        foreach(var (field,title) in new[]{("artists","Artistas favoritos"),("albums","Álbumes más escuchados")}){
            var top=data.GetProperty(field).EnumerateArray().Select(x=>x[0].ToString()+"    ·    "+Core.Clock(x[1].GetDouble()/1000));
            if(top.Any())Section(sheet,title,Label(string.Join("\n",top)));
        }
    }
    bool showLyrics=true, hasLyrics;
    void WireAlbum()
    {
        NowPrev.Click+=(_,_)=>Cmd("prev");
        NowNext.Click+=(_,_)=>Cmd("next");
        NowPlay.Click+=(_,_)=>Run(new{op="toggle"});
        NowMute.Click+=(_,_)=>Run(new{op="mute"});
        NowMix.Click+=(_,_)=>Shuffle();
        NowLoop.Click+=(_,_)=>Repeat();
        NowWords.Click+=(_,_)=>{showLyrics=!showLyrics;ArrangeAlbum();};
        NowQueue.Click+=(_,_)=>Go("Cola");
        NowDevice.Click+=(_,_)=>Signal();
        CollapseAlbum.Click+=(_,_)=>ExpandAlbum();
        InspectPath.Click+=(_,_)=>Signal();
        EditSound.Click+=(_,_)=>Go("Audio y DSP");
        StopPlayback.Click+=(_,_)=>Cmd("stop");
        ShowSpectrum.Click+=(_,_)=>{
            if(ShowSpectrum.IsChecked&&spectrum==null){
                spectrum=new CanvasControl();
                spectrum.Draw+=DrawMeters;
                SpectrumHost.Children.Add(spectrum);
            }
            SpectrumHost.Visibility=ShowSpectrum.IsChecked?Visibility.Visible:Visibility.Collapsed;
            ArrangeAlbum();
        };
        NowDetails.SizeChanged+=(_,_)=>ArrangeAlbum();
    }

    void ShowAlbum(bool expanded)
    {
        Body.Visibility=Deck.Visibility=expanded?Visibility.Collapsed:Visibility.Visible;
        Immersive.Visibility=expanded?Visibility.Visible:Visibility.Collapsed;
        Surface();
        if(!expanded){
            LargeArt.Source=null;
            Verse.Items.Clear();
            hasLyrics=false;
        }
    }

    void Now()
    {
        UpdateAlbum();
        ArrangeAlbum();
        Reveal(AlbumLayout);
    }

    void ArrangeAlbum()
    {
        if(page!="Reproducción"||Root.ActualWidth<1||Root.ActualHeight<1)return;
        bool lyrics=hasLyrics&&showLyrics;
        bool columns=lyrics&&Root.ActualWidth>=760;
        double width=Math.Max(140,Root.ActualWidth-56);
        double controls=NowDetails.ActualHeight>0?NowDetails.ActualHeight:210;
        double available=Math.Max(116,Root.ActualHeight-controls-112);
        double side=Math.Floor(Math.Min(available,Math.Min(Root.ActualHeight*.61,
            columns?width*.46:width)));
        Focal.Width=Focal.Height=side;
        NowDetails.Width=Math.Min(width,Math.Max(308,side));
        NowWords.Visibility=hasLyrics?Visibility.Visible:Visibility.Collapsed;
        NowWords.Opacity=showLyrics?1:.52;
        Focal.Visibility=lyrics&&!columns?Visibility.Collapsed:Visibility.Visible;
        Verse.Visibility=lyrics?Visibility.Visible:Visibility.Collapsed;
        if(!lyrics)return;
        // Narrow windows switch between the artwork and lyrics, preserving
        // the transport position and space for one large cover.
        Grid.SetColumn(Verse,columns?1:0);
        Grid.SetRowSpan(Verse,columns?2:1);
        Verse.Margin=columns?new Thickness(46,0,0,0):new Thickness(0);
        Verse.Height=columns?side+controls:side;
        Verse.Width=columns?Math.Min(575,width-NowDetails.Width-46):NowDetails.Width;
    }

    void Fullscreen()
    {
        var kind=Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen;
        AppWindow.SetPresenter(AppWindow.Presenter.Kind==kind?Microsoft.UI.Windowing.AppWindowPresenterKind.Default:kind);
    }

    void UpdateAlbum()
    {
        if(LargeArt.Source!=Cover.Source){
            LargeArt.Source=Cover.Source;
            if(Cover.Source!=null)Reveal(LargeArt);
        }
        ArtFallback.Visibility=Cover.Source==null?Visibility.Visible:Visibility.Collapsed;
        NowTitle.Text=Song.Text;
        NowArtist.Text=Artist.Text;
        NowFormat.Text=string.Join("  ·  ",new[]{frame[73]==1?"BIT-PERFECT":state.B("bit")?"":"DSP",Format.Text}.Where(s=>s.Length!=0));
        Elapsed.Text=Clock.Text;
        Remaining.Text="−"+Core.Clock(frame[69]-frame[68]);
        NowMix.Content=Mix.Content;NowMix.Opacity=Mix.Opacity;
        NowLoop.Content=Loop.Content;NowLoop.Opacity=Loop.Opacity;
        NowPlay.Content=Play.Content;NowMute.Content=Mute.Content;
        ToolTipService.SetToolTip(NowMix,ToolTipService.GetToolTip(Mix));
        ToolTipService.SetToolTip(NowLoop,ToolTipService.GetToolTip(Loop));
        ToolTipService.SetToolTip(NowVolume,state.S("volumeMode"));
        ToolTipService.SetToolTip(NowArtist,string.Join(" · ",new[]{Artist.Text,state.S("year"),state.S("genre")}.Where(s=>s.Length!=0)));
        UpdateLyrics();
    }

    static bool IsVerse(string text)
    {
        // LRC metadata and empty timestamps alone do not constitute lyrics.
        var rest=text.Trim();
        while(rest.StartsWith('[')){
            int end=rest.IndexOf(']');
            if(end<1||!rest[..end].Contains(':'))break;
            rest=rest[(end+1)..].TrimStart();
        }
        return rest.Length>0;
    }

    void SetLyrics(string[] timed,string plain)
    {
        Verse.Items.Clear();
        activeLine=-1;
        lines=timed;
        string[] shown=timed.Length>0?timed:plain.Split('\n').Where(IsVerse).ToArray();
        hasLyrics=shown.Any(IsVerse);
        if(hasLyrics){
            foreach(string line in shown){
                var t=Label(line.TrimEnd(),23,true);
                t.Margin=new Thickness(0,9,0,9);
                t.Opacity=timed.Length==0?.9:.52;
                Verse.Items.Add(t);
            }
        }
        ArrangeAlbum();
    }

    void UpdateLyrics()
    {
        var key=entry+"|"+state.S("path");
        if(!state.B("lyricsReady")||state.S("path").Length==0){
            if(hasLyrics||lyricsKey.Length!=0)SetLyrics(Array.Empty<string>(),"");
            lyricsKey="";
            return;
        }
        if(lyricsKey!=key){
            var lyrics=Core.Get("lyrics");
            SetLyrics(lyrics.GetProperty("lines").EnumerateArray().Select(x=>x[1].ToString()).ToArray(),lyrics.S("plain"));
            lyricsKey=key;
        }
        if(!hasLyrics||!showLyrics)return;
        int index=int.TryParse(state.S("lineIndex"),out var at)?at:-1;
        if(index>=lines.Length||index==activeLine)return;
        if(activeLine>=0&&Verse.Items[activeLine] is TextBlock prior){
            prior.Opacity=.52;prior.FontSize=23;prior.ClearValue(TextBlock.ForegroundProperty);
        }
        activeLine=index;
        if(index<0)return;
        var current=(TextBlock)Verse.Items[index];
        current.Opacity=1;current.Foreground=Brush(Colors.White);current.FontSize=29;
        Verse.ScrollIntoView(current,ScrollIntoViewAlignment.Leading);
        Reveal(current);
    }
    async void Signal()
    {
        var stack=Stack(14);int i=0;
        foreach(var stage in state.GetProperty("signal").EnumerateArray()){
            var heading=Label($"{++i:00}   {stage.S("name")}",16,true);if(stage.B("lossless"))heading.Foreground=Accent;
            stack.Children.Add(heading);stack.Children.Add(Label(stage.S("detail")));
        }
        if(i==0)stack.Children.Add(Label("Abre una pista para comprobar los cuatro pasos de salida."));
        await Ask("Ruta de señal",stack,"Listo");
    }
    void Key(object sender,KeyRoutedEventArgs e)
    {
        if(dialog)return;
        var focused=FocusManager.GetFocusedElement(Root.XamlRoot);
        if(ReferenceEquals(focused,Search)&&e.Key==VirtualKey.Escape){
            if(page=="Paleta")Go(previous);
            else{Search.Text="";Palette.Focus(FocusState.Programmatic);}
            e.Handled=true;return;
        }
        if(focused is TextBox or PasswordBox or NumberBox||e.OriginalSource is TextBox or PasswordBox or NumberBox)return;
        var k=e.Key;
        bool ctrl=(Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control)&Windows.UI.Core.CoreVirtualKeyStates.Down)!=0;
        if(ctrl&&k!=VirtualKey.C)return;
        if(focused is Slider or ComboBox&&k is not (VirtualKey.Escape or VirtualKey.F2 or VirtualKey.F11 or VirtualKey.F12 or VirtualKey.Space))return;
        int n=(int)k;bool files=page is "Explorador" or "Carpetas";
        if(files&&n>=49&&n<=53){if(page=="Carpetas")Go("Explorador");LoadFolder(Core.Call(new{op="browser",bookmark=n-48}));}
        else if(files&&k is VirtualKey.P or VirtualKey.Space)BrowserPlay(false);
        else if(files&&k==VirtualKey.E)BrowserPlay(true);
        else if(files&&k==VirtualKey.G)GotoPath();
        else if(files&&n==191)Search.Focus(FocusState.Programmatic);
        else if(files&&k is VirtualKey.Back or VirtualKey.Left){
            if(page=="Carpetas")Go("Inicio");else OpenFolder(browserItems.FirstOrDefault(b=>b.S("kind")=="ParentDir").S("path"));
        }
        else if(files&&k==VirtualKey.Right)chosen?.Open?.Invoke();
        else if(page=="Audio y DSP"&&k is VirtualKey.Left or VirtualKey.Right or VirtualKey.Up or VirtualKey.Down or VirtualKey.X or VirtualKey.Number0 or VirtualKey.NumberPad0)EqKey(k);
        else switch(k){
            case VirtualKey.F2:Go("Paleta");break;
            case VirtualKey.L:Go("Canciones");Search.Focus(FocusState.Programmatic);break;
            case VirtualKey.E:Go(page=="Audio y DSP"?previous:"Audio y DSP");break;
            case VirtualKey.O:case VirtualKey.Tab:Go(files?previous:"Explorador");break;
            case VirtualKey.F11:Fullscreen();break;
            case VirtualKey.F12:ExpandAlbum();break;
            case VirtualKey.Space:Run(new{op="toggle"});break;
            case VirtualKey.N:Cmd("next");break;
            case VirtualKey.P:Cmd("prev");break;
            case VirtualKey.B:Run(new{op="bit"});break;
            case VirtualKey.M:Run(new{op="mute"});break;
            case VirtualKey.R:Run(new{op="rg"});break;
            case VirtualKey.A:Run(new{op="analyze"});break;
            case VirtualKey.T:Run(new{op="timing"});break;
            case VirtualKey.Right:case VirtualKey.Left:Run(new{op="relative",value=k==VirtualKey.Right?5:-5});break;
            case VirtualKey.Add:case VirtualKey.Subtract:case (VirtualKey)187:case (VirtualKey)189:
                Run(new{op="volume",value=frame[71]+(n==187||k==VirtualKey.Add?.05:-.05)});break;
            case VirtualKey.Enter:chosen?.Open?.Invoke();break;
            case VirtualKey.Up:case VirtualKey.Down:case VirtualKey.J:case VirtualKey.K:case VirtualKey.PageUp:case VirtualKey.PageDown:case VirtualKey.Home:case VirtualKey.End:
                if(list==null){Go("Cola");}
                if(list!=null&&list.Items.Count>0){
                    int delta=k switch{VirtualKey.PageUp=>-10,VirtualKey.PageDown=>10,VirtualKey.Home=>-list.Items.Count,VirtualKey.End=>list.Items.Count,VirtualKey.K or VirtualKey.Up=>-1,_=>1};
                    list.SelectedIndex=Math.Clamp(list.SelectedIndex+delta,0,list.Items.Count-1);list.ScrollIntoView(list.SelectedItem);
                }break;
            case VirtualKey.Escape:
                if(AppWindow.Presenter.Kind==Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen)Fullscreen();
                else if(page=="Reproducción")ExpandAlbum();
                else if(page=="Inicio")Close();
                else Go(page=="Explorador"?"Carpetas":"Inicio");
                break;
            case VirtualKey.C when ctrl:case VirtualKey.Q:Close();break;
            default:return;
        }
        e.Handled=true;
    }
}
