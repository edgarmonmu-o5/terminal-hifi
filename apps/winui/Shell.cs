using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml.Controls.Primitives;
using System.IO;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    int dockTab;
    string queueKey="",recentKey="",sideKey="";
    int sideIndex=-1;
    double volumeEdit;
    bool movingVolume;
    ListView? trackList;
    static Visibility Visible(bool show)=>show?Visibility.Visible:Visibility.Collapsed;

    void WireShell()
    {
        if(AppWindowTitleBar.IsCustomizationSupported()){
            ExtendsContentIntoTitleBar=true;
            SetTitleBar(Brand);
        }
        Hamburger.Click+=(_,_)=>Menu();
        SmallArt.Click+=(_,_)=>ExpandAlbum();
        SmallPlay.Click+=(_,_)=>Run(new{op="toggle"});
        SmallNext.Click+=(_,_)=>Cmd("next");
        SmallQueue.Click+=(_,_)=>Go("Cola");
        QuickBit.Click+=(_,_)=>ChangeBit();
        NowBit.Click+=(_,_)=>ChangeBit();
        Route.Click+=(_,_)=>ChooseOutput();
        TabNow.Click+=(_,_)=>Side(0);
        var views=new MenuFlyout();
        Option(views,"Ahora suena",()=>Side(0));
        Option(views,"Cola",()=>Side(1));
        Option(views,"Letras",()=>Side(2));
        TabNow.ContextFlyout=views;
        ExpandArt.ContextFlyout=views;
        RecentTitle.Click+=(_,_)=>Go("Historial");
        RecentList.ItemClick+=(_,e)=>((MusicRow)e.ClickedItem).Open?.Invoke();
        SideQueue.DoubleTapped+=(_,_)=>{if(SideQueue.SelectedItem is MusicRow item)item.Open?.Invoke();};
        SideQueue.ContainerContentChanging+=LoadContainer;
        RecentList.ContainerContentChanging+=LoadContainer;
        CoverPane.SizeChanged+=(_,_)=>SizeCover();
        View.SizeChanged+=(_,_)=>{TrackLayout();SizeTiles();};
        Side(0);
    }
    void ChangeBit(){
        bool requesting=!state.B("bit");
        if(Run(new{op="bit"})){
            state=Core.Get("state");
            if(page is "Audio y DSP" or "Configuración")Go(page);
            if(requesting&&!state.B("bit"))Warn("El dispositivo rechazó Bit-Perfect. Se usa la salida compartida.");
        }
    }
    void ChooseOutput(){
        try{
            var flyout=new MenuFlyout();
            var current=Core.Get("config").S("device");
            void Device(string id,string name){
                var item=new MenuFlyoutItem{Text=(id==current?"✓  ":"")+name};
                item.Click+=(_,_)=>{
                    if(id!=current&&Run(new{op="device",text=id})&&page is "Audio y DSP" or "Configuración")Go(page);
                };
                flyout.Items.Add(item);
            }
            Device("","Automático · seguir a Windows");
            foreach(var d in Core.Get("devices").EnumerateArray())Device(d.S("id"),d.S("name"));
            flyout.Items.Add(new MenuFlyoutSeparator());
            Option(flyout,"Ruta de señal",Signal);
            flyout.ShowAt(Route);
        }catch(Exception ex){Warn(ex.Message);}
    }
    void LayoutShell()
    {
        double w=Root.ActualWidth,h=Root.ActualHeight;
        if(w<1||h<1)return;
        bool expanded=page=="Reproducción",compact=w<830||h<568;
        bool rail=w>=1030&&h>=610;
        TopBar.Visibility=Visible(!expanded);
        Rail.Visibility=Visible(rail);
        Pane.Width=new GridLength(rail?Math.Clamp(w*.158,174,261):0);
        PlayerColumn.Width=new GridLength(compact?0:Math.Clamp(w*.218,253,412));
        Deck.Visibility=Visible(!expanded&&!compact);
        SmallDeck.Visibility=Visible(!expanded&&compact);
        SmallVolume.Visibility=Visible(w>=430);
        SmallPercent.Visibility=Visible(w>=500);
        Hamburger.Visibility=Visible(!rail);
        BrandName.Visibility=Visible(w>=700);
        TopBar.ColumnDefinitions[0].Width=new GridLength(w<700?36:Math.Clamp(w*.265,180,510));
        TopBar.ColumnDefinitions[2].Width=new GridLength(w<700?136:Math.Clamp(w*.265,180,510));
        Body.ColumnSpacing=w<1150?8:14;
        Body.Margin=new Thickness(rail?14:2,0,compact?2:14,12);
        Panel.Padding=new Thickness(w>=1280?22:13,15,w>=1280?22:13,11);
        Deck.Padding=new Thickness(w<1300?12:17,10, w<1300?12:17,10);
        Heading.FontSize=w<920?22:28;
        Nav.MaxHeight=Math.Max(155,h-256);
        Recents.Visibility=Visible(h>=700);
        MeterHost.Height=h<800?56:76;
        if(expanded)ArrangeAlbum();
        SizeCover();
        TrackLayout();
    }
    void SizeCover(){
        double side=Math.Max(36,Math.Floor(Math.Min(CoverPane.ActualWidth,(CoverPane.ActualHeight-118)/1.15)));
        ExpandArt.Width=ExpandArt.Height=side;
    }
    void TrackLayout(){
        bool full=trackList!=null&&View.ActualWidth>=525;
        Columns.Visibility=Visible(full);
        if(trackList!=null)trackList.ItemTemplate=(DataTemplate)Root.Resources[full?"TrackRow":"SongRow"];
        if(Shelf.Children.Count>0)Shelf.Visibility=Visible(Root.ActualHeight>=730);
    }
    void Side(int index){
        dockTab=index;
        CoverPane.Visibility=Visible(index==0);
        SideQueue.Visibility=Visible(index==1);
        SideVerse.Visibility=Visible(index==2);
        TabNow.Content=index switch{1=>"Cola   ×",2=>"Letras   ×",_=>"Ahora suena"};
        queueKey=sideKey="";
        RefreshSide();
    }
    void RefreshSide(){
        if(page=="Reproducción")return;
        string stamp=state.S("entry")+"."+state.S("queueSize")+"."+state.S("revision");
        if(recentKey!=stamp&&Rail.Visibility==Visibility.Visible){
            recentKey=stamp;
            RecentList.ItemsSource=Core.Get("history").EnumerateArray().Reverse().Take(5)
                .Select((x,i)=>EntryRow(x,i,false)).ToList();
        }
        if(dockTab==1&&queueKey!=stamp){
            queueKey=stamp;
            var items=Core.Get("queue").EnumerateArray().Select((x,i)=>EntryRow(x,i,true)).ToList();
            SideQueue.ItemsSource=items;
            if(items.Count>0){
                SideQueue.SelectedIndex=Math.Clamp((int)frame[74],0,items.Count-1);
                SideQueue.ScrollIntoView(SideQueue.SelectedItem);
            }
        }
        if(dockTab!=2)return;
        string key=state.S("path")+"|"+entry+"|"+state.B("lyricsReady");
        if(key!=sideKey){
            SideVerse.Items.Clear();sideKey=key;sideIndex=-1;
            if(state.B("lyricsReady")){
                var lyrics=Core.Get("lyrics");
                var timed=lyrics.GetProperty("lines").EnumerateArray().Select(x=>x[1].ToString()).ToArray();
                foreach(var line in timed.Length==0?lyrics.S("plain").Split('\n').Where(IsVerse).ToArray():timed){
                    var row=Label(line.Trim(),16,true);row.Margin=new Thickness(0,7,0,7);
                    row.Opacity=timed.Length>0?.6:1;
                    SideVerse.Items.Add(row);
                }
            }
            if(SideVerse.Items.Count==0)SideVerse.Items.Add(Label("Esta pista no tiene letra.",14));
        }
        int n=int.TryParse(state.S("lineIndex"),out var at)?at:-1;
        if(n==sideIndex||n>=SideVerse.Items.Count)return;
        if(sideIndex>=0&&SideVerse.Items[sideIndex] is TextBlock prior){
            prior.Opacity=.6;prior.ClearValue(TextBlock.ForegroundProperty);
        }
        sideIndex=n;
        if(n>=0&&SideVerse.Items[n] is TextBlock active){
            active.Foreground=Accent;active.Opacity=1;SideVerse.ScrollIntoView(active,ScrollIntoViewAlignment.Leading);
        }
    }
    void SyncVolume(){
        bool fixedVolume=state.B("fixedVolume");
        SmallVolume.IsEnabled=Volume.IsEnabled=NowVolume.IsEnabled=!fixedVolume;
        var tip=fixedVolume?"El DAC no ofrece volumen físico. Desactiva Bit-Perfect para ajustar el nivel.":state.S("volumeMode");
        ToolTipService.SetToolTip(Volume,tip);ToolTipService.SetToolTip(NowVolume,tip);ToolTipService.SetToolTip(SmallVolume,tip);
        if(!movingVolume&&wall.Elapsed.TotalSeconds-volumeEdit>.24){
            sync=true;
            SmallVolume.Value=NowVolume.Value=Volume.Value=Math.Round(frame[71]*100);
            sync=false;
        }
        Percent.Text=$"{Volume.Value:0}%";
        bool enabled=state.B("bit");
        QuickBit.Content=NowBit.Content=enabled?"✓ Bit-Perfect":"Bit-Perfect";
        if(enabled)QuickBit.Foreground=NowBit.Foreground=Accent;
        if(!enabled){QuickBit.ClearValue(Control.ForegroundProperty);NowBit.ClearValue(Control.ForegroundProperty);}
        ToolTipService.SetToolTip(Route,state.S("output") is {Length:>0} output?output:"Elegir dispositivo de audio");
    }
}
