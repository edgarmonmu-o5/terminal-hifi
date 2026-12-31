using Microsoft.Graphics.Canvas.UI.Xaml;
using Windows.System;
using Microsoft.UI;
using Microsoft.UI.Xaml.Controls.Primitives;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    string lyricsKey="";
    ListView? lyricsList;
    TextBlock? bigTitle,bigArtist,bigMeta;
    Image? bigImage;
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
    void Now()
    {
        Tool("Ruta de señal",Signal);Tool("Pantalla completa",Fullscreen);
        Tool("Espectro",()=>{if(spectrum!=null)spectrum.Visibility=spectrum.Visibility==Visibility.Visible?Visibility.Collapsed:Visibility.Visible;});
        var grid=new Grid{ColumnSpacing=38,Margin=new Thickness(12,0,12,0)};
        grid.ColumnDefinitions.Add(new ColumnDefinition());grid.ColumnDefinitions.Add(new ColumnDefinition());
        var left=new Grid{RowSpacing=8};
        left.RowDefinitions.Add(new RowDefinition());
        for(int i=0;i<4;i++)left.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});
        bigImage=new Image{Stretch=Stretch.Uniform,HorizontalAlignment=HorizontalAlignment.Center};
        left.Children.Add(bigImage);
        bigTitle=Label("",26,true);bigArtist=Label("",16);bigMeta=Label("",12);
        bigMeta.Foreground=Accent;
        spectrum=new CanvasControl{Height=105};spectrum.Draw+=DrawMeters;
        foreach(var e in new FrameworkElement[]{bigTitle,bigArtist,bigMeta,spectrum}){
            Grid.SetRow(e,left.Children.Count);left.Children.Add(e);
        }
        lyricsList=new ListView{SelectionMode=ListViewSelectionMode.Single,IsItemClickEnabled=false};
        Grid.SetColumn(lyricsList,1);grid.Children.Add(left);grid.Children.Add(lyricsList);View.Children.Add(grid);Reveal(grid);UpdateLyrics();
    }
    void Fullscreen()
    {
        var kind=Microsoft.UI.Windowing.AppWindowPresenterKind.FullScreen;
        AppWindow.SetPresenter(AppWindow.Presenter.Kind==kind?Microsoft.UI.Windowing.AppWindowPresenterKind.Default:kind);
    }
    void UpdateLyrics()
    {
        if(lyricsList==null)return;
        if(bigImage!.Source!=Cover.Source)bigImage.Source=Cover.Source;
        bigTitle!.Text=Song.Text;bigArtist!.Text=Artist.Text;
        bigMeta!.Text=string.Join("   ·   ",new[]{Badge.Content.ToString(),Format.Text,state.S("genre"),state.S("year")}.Where(s=>!string.IsNullOrEmpty(s)));
        var key=entry+"|"+state.S("path");
        if(lyricsKey!=key){
            if(cycle%30!=0&&lyricsKey=="pending")return;
            var lyrics=Core.Get("lyrics");var timed=lyrics.GetProperty("lines");
            lines=timed.EnumerateArray().Select(x=>x[1].ToString()).ToArray();
            bool missing=lines.Length==0&&lyrics.S("plain")=="";
            if(missing&&lyricsKey=="pending")return;
            lyricsKey=missing?"pending":key;activeLine=-1;lyricsList.Items.Clear();
            var shown=missing?new[]{"Sin letra disponible","Coloca un archivo .lrc junto a la canción."}:lines.Length==0?lyrics.S("plain").Split('\n'):lines;
            foreach(string line in shown){
                var t=Label(line,22,true);t.Margin=new Thickness(0,9,0,9);t.Opacity=lines.Length==0?.85:.48;lyricsList.Items.Add(t);
            }
        }
        int index=int.TryParse(state.S("lineIndex"),out var at)?at:-1;
        if(index>=lines.Length||index==activeLine)return;
        if(activeLine>=0&&lyricsList.Items[activeLine] is TextBlock prior){prior.Opacity=.48;prior.FontSize=22;prior.ClearValue(TextBlock.ForegroundProperty);}
        activeLine=index;if(index<0)return;
        var current=(TextBlock)lyricsList.Items[index];current.Opacity=1;current.Foreground=Accent;current.FontSize=29;
        lyricsList.ScrollIntoView(current,ScrollIntoViewAlignment.Leading);Reveal(current);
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
        if(focused is Slider or ComboBox&&k!=VirtualKey.Escape&&k!=VirtualKey.F2&&k!=VirtualKey.Space)return;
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
            case VirtualKey.Escape:if(page=="Inicio")Close();else Go(page=="Explorador"?"Carpetas":"Inicio");break;
            case VirtualKey.C when ctrl:case VirtualKey.Q:Close();break;
            default:return;
        }
        e.Handled=true;
    }
}
