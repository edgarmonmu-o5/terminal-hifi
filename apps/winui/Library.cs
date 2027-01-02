using Microsoft.UI;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml.Controls.Primitives;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using Windows.Storage.Pickers;
using WinRT.Interop;
namespace TerminalHiFi;

public sealed class MusicRow : INotifyPropertyChanged
{
    public string Name{get;init;}="";
    public string Detail{get;init;}="";
    public string End{get;init;}="";
    public string Glyph{get;init;}="\uE8D6";
    public string File{get;init;}="";
    double side=135;
    public double Side{get=>side;set{if(side==value)return;side=value;PropertyChanged?.Invoke(this,new(nameof(Side)));}}
    public int Id,Album,Track;
    public string Kind{get;init;}="";
    public string Artist{get;init;}="";
    public string Technical{get;init;}="";
    public string AlbumName{get;init;}="";
    public string Entry{get;init;}="";
    public Action? Open;
    internal bool Loading;
    BitmapImage? image;
    public BitmapImage? Art {get=>image;set{image=value;PropertyChanged?.Invoke(this,new(nameof(Art)));}}
    public event PropertyChangedEventHandler? PropertyChanged;
}

public sealed partial class MainWindow
{
    ListViewBase? list;
    MusicRow? chosen=>list?.SelectedItem as MusicRow;
    int filterRevision;
    string folder="",browse="",genre="";
    int album,collection,playlist;
    bool dialog;
    List<JsonElement> browserItems=new();
    static StackPanel Horizontal(double gap=8)=>new(){Orientation=Orientation.Horizontal,Spacing=gap};
    static StackPanel Stack(double gap=12)=>new(){Spacing=gap};
    static TextBlock Label(string s,double size=14,bool bold=false)=>new(){Text=s,FontSize=size,TextWrapping=TextWrapping.Wrap,FontWeight=bold?FontWeights.SemiBold:FontWeights.Normal,VerticalAlignment=VerticalAlignment.Center};
    static Button ButtonFor(string text,Action act)
    {
        var b=new Button{Content=text,CornerRadius=new CornerRadius(8),Padding=new Thickness(13,7,13,7)};
        b.Click+=(_,_)=>act();return b;
    }
    void Tool(string text,Action act)=>Tools.Children.Add(ButtonFor(text,act));
    void Section(StackPanel parent,string title,params UIElement[] children)
    {
        var inner=Stack();inner.Children.Add(Label(title,18,true));
        foreach(var c in children)inner.Children.Add(c);
        parent.Children.Add(new Border{CornerRadius=new CornerRadius(14),BorderThickness=new Thickness(1),BorderBrush=Brush(Ink(42,173,188,210)),Background=Brush(Ink(22,148,166,192)),Padding=new Thickness(18),Child=inner});
    }
    StackPanel Sheet()
    {
        var panel=Stack(16);
        View.Children.Add(new ScrollViewer{Content=panel,VerticalScrollBarVisibility=ScrollBarVisibility.Auto});return panel;
    }
    async Task<bool> Ask(string title,object content,string ok="Aceptar")
    {
        if(dialog||closing)return false;dialog=true;
        try{
            var box=new ContentDialog{XamlRoot=Root.XamlRoot,Title=title,Content=content,PrimaryButtonText=ok,CloseButtonText="Cancelar",RequestedTheme=Root.ActualTheme};
            return await box.ShowAsync()==ContentDialogResult.Primary;
        }finally{dialog=false;}
    }
    async void Prompt(string title,string initial,Action<string> submit)
    {
        var input=new TextBox{Text=initial,MinWidth=310,MaxLength=1500};
        if(await Ask(title,input)&&!string.IsNullOrWhiteSpace(input.Text)){
            try{submit(input.Text.Trim());}catch(Exception ex){Warn(ex.Message);}
        }
    }
    void WithRow(Action<MusicRow> act){if(chosen is MusicRow r)act(r);else Warn("Selecciona una fila primero.");}
    void Rows(IEnumerable<MusicRow> data,bool tiles=false,bool reorder=false)
    {
        View.Children.Clear();
        var items=new ObservableCollection<MusicRow>(data);
        if(items.Count==0){
            var empty=Stack();empty.HorizontalAlignment=HorizontalAlignment.Center;empty.VerticalAlignment=VerticalAlignment.Center;
            empty.Children.Add(Label("Sin elementos",22,true));empty.Children.Add(Label(page=="Playlists"?"Crea tu primera lista con el botón superior.":"Agrega una carpeta o cambia la búsqueda."));
            empty.Children.Add(ButtonFor("Agregar carpeta de música",AddRoot));View.Children.Add(empty);list=null;return;
        }
        ListViewBase view=tiles?new GridView():new ListView();
        list=view;view.ItemsSource=items;view.SelectionMode=tiles?ListViewSelectionMode.None:ListViewSelectionMode.Single;
        view.ItemTemplate=(DataTemplate)Root.Resources[tiles?"AlbumTile":"SongRow"];
        view.ContainerContentChanging+=LoadContainer;
        if(!tiles)view.DoubleTapped+=(_,_)=>chosen?.Open?.Invoke();
        if(tiles){view.IsItemClickEnabled=true;view.ItemClick+=(_,e)=>((MusicRow)e.ClickedItem).Open?.Invoke();}
        if(reorder){
            view.CanReorderItems=true;view.CanDragItems=true;view.AllowDrop=true;
            view.DragItemsCompleted+=(_,e)=>{
                if(e.Items.FirstOrDefault() is not MusicRow moved)return;
                int from=moved.Id,to=items.IndexOf(moved);
                if(to>=0&&from!=to){Cmd($"qmove {from+1} {to+1}");Go("Cola");}
            };
        }
        if(!tiles)view.SelectedIndex=page=="Cola"?Math.Clamp((int)frame[74],0,items.Count-1):0;
        View.Children.Add(view);
        if(tiles)SizeTiles();
        Reveal(view);
    }
    void SizeTiles(){
        if(list is not GridView grid||View.ActualWidth<100)return;
        double width=View.ActualWidth-18;
        int columns=Math.Max(1,(int)Math.Round(width/218));
        double side=Math.Clamp(Math.Floor(width/columns)-32,100,244);
        foreach(MusicRow row in grid.Items)row.Side=side;
    }
    void Go(string targetPage)
    {
        if(closing)return;
        if(page!=targetPage){previous=page==""?"Inicio":page;page=targetPage;}
        if(page!="Paleta")Run(new{op="dismiss"});
        generation++;filterRevision++;
        navSync=true;Nav.SelectedIndex=Array.IndexOf(navPages,page);navSync=false;
        changingText=true;Search.Text=page=="Paleta"?":":"";changingText=false;
        Search.PlaceholderText=page switch{"Paleta"=>"Escribe :help","Explorador"=>"Filtrar carpeta",_=>"Buscar música, artista o álbum…"};
        Search.Visibility=page=="Reproducción"?Visibility.Collapsed:Visibility.Visible;
        Back.Visibility=page=="Inicio"?Visibility.Collapsed:Visibility.Visible;
        syncOutputControls=null;
        ResetCatalog();
        ToolTipService.SetToolTip(Heading,null);
        Heading.Visibility=Visible(page!="Inicio");Heading.Text=page;Tools.Children.Clear();list=null;lyricsKey="";
        ShowAlbum(page=="Reproducción");
        View.Children.Clear();openingPage=OpenPage(generation);
    }
    async Task OpenPage(int rev)
    {
        try{
            config=Core.Get("config");

            switch(page){
             case "Inicio":await Home(rev);break;
             case "Playlists":case "Colecciones":await Groups(rev);break;
             case "Carpetas":case "Explorador":await Browse(rev);break;
             case "Cola":case "Historial":QueueView();break;
             case "Reproducción":Now();break;
             case "Configuración":Settings(false);break;
             case "Ayuda":Settings(true);break;
             case "Audio y DSP":Audio();break;
             case "Paleta":Tool("Ejecutar",SubmitSearch);Tool("Ayuda",()=>Go("Ayuda"));Search.Focus(FocusState.Programmatic);Search.SelectionStart=1;break;
             case "Géneros":
                var genres=await Core.Query(new{op="genres"});if(rev!=generation)return;
                Rows(genres.EnumerateArray().Select(x=>new MusicRow{Name=x.ToString(),Glyph="\uE8EC",Open=()=>{genre=x.ToString();Go("Género");}}),true);break;
             default:await Catalog(rev,"");break;
            }
        }catch(Exception ex){if(testing)throw new InvalidOperationException(page,ex);Warn(ex.Message);}
    }
    void Menu()
    {
        var menu=new MenuFlyout();
        foreach(string name in pages.Append("Configuración")){var option=new MenuFlyoutItem{Text=name};option.Click+=(_,_)=>Go(name);menu.Items.Add(option);}
        menu.ShowAt(Hamburger);
    }
    async void SearchChanged()
    {
        if(page=="Paleta")return;
        if(page=="Explorador"){BrowserRows();return;}
        if(page=="Carpetas"){RootRows();return;}
        var term=Search.Text;int revision=++filterRevision;
        await Task.Delay(170);if(revision!=filterRevision||closing)return;
        if(term.Length==0){Go(page);return;}
        try{
            int rev=++generation;syncOutputControls=null;Heading.Visibility=Visibility.Visible;Heading.Text="Resultados";Tools.Children.Clear();list=null;ResetCatalog();
            await Catalog(rev,term);
        }catch(Exception e){Warn(e.Message);}
    }
    void SubmitSearch()
    {
        if(page=="Paleta"){
            try{
                if(Search.Text.StartsWith(':'))PaletteRows(Core.Call(new{op="palette",text=Search.Text}));
                else{var q=Search.Text;Go("Canciones");Search.Text=q;Search.Focus(FocusState.Programmatic);}
            }catch(Exception e){Warn(e.Message);}
        }else chosen?.Open?.Invoke();
    }
    void PaletteRows(JsonElement data)
    {
        Warn(data.S("message"));Rows(data.GetProperty("items").EnumerateArray().Select(x=>new MusicRow{Name=x.S("name"),Open=()=>{
            var next=Core.Call(new{op="pick",id=x.I("id")});if(next.B("open"))PaletteRows(next);else Go("Reproducción");
        }}));list?.Focus(FocusState.Programmatic);
    }
    static MusicRow SongRowFor(JsonElement t,Action action)
    {
        var s=t.GetProperty("source");string path=s.S("path");
        int bits=t.I("bits"),rate=t.I("rate");
        var technical=t.S("format").ToUpperInvariant();
        if(bits>0&&rate>0&&rate<=768000)technical+=$" {bits}/{rate/1000.0:0.#}";
        string albumTitle=s.S("album")+(t.I("year")>0?" · "+t.S("year"):"");
        return new MusicRow{Kind="track",Artist=s.S("artist"),AlbumName=albumTitle,Technical=technical,Name=(t.B("available")?"":"× ")+(s.S("title") is {Length:>0} title?title:Path.GetFileName(path)),
         Detail=string.Join("   ·   ",new[]{s.S("artist"),s.S("album"),t.S("genre"),t.S("format")}.Where(x=>x.Length>0)),
         End=Core.Clock(t.I("duration_ms")/1000d),File=path,Id=t.I("id"),Album=t.I("album_id"),Open=action};
    }
    int songOrder;
    static IEnumerable<JsonElement> OrderedSongs(IEnumerable<JsonElement> songs,int order){
        var cmp=StringComparer.CurrentCultureIgnoreCase;
        string Tag(JsonElement t,string name)=>t.GetProperty("source").S(name);
        return order switch{
            0=>songs.OrderBy(t=>Tag(t,"title"),cmp).ThenBy(t=>Tag(t,"artist"),cmp),
            1=>songs.OrderBy(t=>t.I("year")==0?int.MaxValue:t.I("year")).ThenBy(t=>Tag(t,"album"),cmp),
            2=>songs.OrderBy(t=>Tag(t,"album"),cmp).ThenBy(t=>t.I("album_id")),
            3=>songs.OrderBy(t=>Tag(t,"artist"),cmp).ThenBy(t=>Tag(t,"album"),cmp),
            _=>songs
        };
    }
    async Task Catalog(int rev,string text)
    {
        string op=text!=""?"search":page switch{"Álbum"=>"album","Género"=>"genre","Colección"=>"collection","Lista"=>"list",_=>"search"};
        int id=op switch{"album"=>album,"collection"=>collection,_=>playlist};
        var tracks=new List<JsonElement>();
        do{
            var result=await Core.Query(new{op,text=op=="genre"?genre:text,id,offset=tracks.Count});
            if(rev!=generation)return;
            tracks.AddRange(result.EnumerateArray());
            if(op!="search"||result.GetArrayLength()<500)break;
        }while(true);
        if(text==""&&page=="Álbumes"){
            var albums=AlbumRows(tracks,id=>{album=id;Go("Álbum");});
            CountLabel.Text=$"{albums.Count} álbumes";
            Rows(albums,true);return;
        }
        if(op=="album"&&tracks.Count!=0)Heading.Text=tracks[0].GetProperty("source").S("album");
        if(op=="genre")Heading.Text=genre;
        if(page=="Canciones"&&text==""){Heading.Text="Todas las canciones";if(tracks.Count>0)AlbumShelf(tracks);}
        CountLabel.Text=$"{tracks.Count} pistas";
        if(tracks.Count>0){
            void Start(bool shuffle){
                if(shuffle&&!Cmd($"shuffle track {DateTime.UtcNow.Ticks}"))return;
                if(op=="list")Cmd($"play-list {id}");
                else Run(new{op="playIds",ids=tracks.Where(t=>t.B("available")).Select(t=>t.I("id"))});
            }
            Primary("▶   Reproducir",()=>Start(false));
            Tool("Aleatorio",()=>Start(true));
        }
        void Present(){
            Rows(tracks.Select((t,index)=>SongRowFor(t,()=>{
                if(op=="list")Run(new{op="list-play",list=playlist,id=index});
                else Run(new{op="playIds",ids=tracks.Skip(index).Where(x=>x.B("available")).Select(x=>x.I("id"))});
            })));
            trackList=list as ListView;TrackLayout();
        }
        if(page=="Canciones"&&tracks.Count>0){
            var original=tracks;
            var order=Choice(new[]{"Título · A a Z","Año","Álbum","Artista"},songOrder);
            ToolTipService.SetToolTip(order,"Ordenar canciones");
            Tools.Children.Add(Label("Ordenar por",13));
            Tools.Children.Add(order);
            void Sort(){
                if(generation!=rev||order.SelectedIndex<0)return;
                songOrder=order.SelectedIndex;
                tracks=OrderedSongs(original,songOrder).ToList();
                Present();
            }
            order.SelectionChanged+=(_,_)=>Sort();
            Sort();
        }else Present();
    }
    void MoveList(int dir)
    {
        if(list==null)return;int i=list.SelectedIndex;
        if(i>=0&&i+dir>=0&&i+dir<list.Items.Count&&Cmd($"move {playlist} {i+1} {i+dir+1}"))Go("Lista");
    }
    async Task Groups(int rev)
    {
        bool lists=page=="Playlists";Tool(lists?"+ Playlist":"+ Colección",()=>Prompt("Nombre","",n=>{if(Cmd((lists?"new ":"new-collection ")+n))Go(page);}));
        Tool("Abrir",()=>WithRow(r=>r.Open?.Invoke()));
        if(lists){
            Tool("Importar",()=>PickFile("import",".m3u",".m3u8"));
        }
        var data=await Core.Query(new{op=lists?"lists":"collections"});if(rev!=generation)return;
        Rows(data.EnumerateArray().Select(x=>new MusicRow{Kind=lists?"playlist":"collection",Name=x[1].ToString(),Id=x[0].GetInt32(),Glyph=lists?"\uE8FD":"\uE8B7",Open=()=>{
            if(lists){playlist=x[0].GetInt32();Go("Lista");}else{collection=x[0].GetInt32();Go("Colección");}
        }}));
    }
    async Task<JsonElement?> PickGroup(bool lists)
    {
        var data=await Core.Query(new{op=lists?"lists":"collections"});
        var input=new ComboBox{MinWidth=300,ItemsSource=data.EnumerateArray().Select(x=>x[1].ToString()).ToList(),SelectedIndex=0};
        if(data.GetArrayLength()==0){Warn(lists?"Crea una playlist primero.":"Crea una colección primero.");Go(lists?"Playlists":"Colecciones");return null;}
        if(await Ask(lists?"Agregar a playlist":"Asignar álbum",input)&&input.SelectedIndex>=0)return data[input.SelectedIndex];return null;
    }
    async void AddToList(MusicRow r,bool whole)
    {
        try{if(await PickGroup(true) is JsonElement selected&&Cmd($"{(whole?"add-album":"add")} {selected[0]} {(whole?r.Album:r.Id)}"))Warn("Agregado a "+selected[1]);}catch(Exception ex){Warn(ex.Message);}
    }
    async void Assign(int id)
    {
        try{if(await PickGroup(false) is JsonElement selected&&Cmd($"assign {id} {selected[1]}"))Warn("Álbum en "+selected[1]);}catch(Exception ex){Warn(ex.Message);}
    }
    async void RemoveAlbum(int id)
    {
        var groups=await Core.Query(new{op="collections"});
        var g=groups.EnumerateArray().First(x=>x[0].GetInt32()==collection);
        if(Cmd($"unassign {id} {g[1]}"))Go("Colección");
    }
    async void PickFile(string cmd,params string[] extensions)
    {
        try{
            var pick=new FileOpenPicker();InitializeWithWindow.Initialize(pick,hwnd);
            foreach(var ext in extensions)pick.FileTypeFilter.Add(ext);
            var file=await pick.PickSingleFileAsync();if(file!=null&&Cmd(cmd+" "+file.Path))Go(page);
        }catch(Exception e){Warn(e.Message);}
    }
    async void SaveList(int id)
    {
        try{
            var pick=new FileSavePicker{SuggestedFileName="Mi lista"};InitializeWithWindow.Initialize(pick,hwnd);
            pick.FileTypeChoices.Add("M3U8",new List<string>{".m3u8"});pick.FileTypeChoices.Add("M3U",new List<string>{".m3u"});
            var file=await pick.PickSaveFileAsync();if(file==null)return;
            if((await file.GetBasicPropertiesAsync()).Size!=0){Warn("Usa un archivo nuevo para evitar sobrescribir una lista.");return;}
            var temp=Path.Combine(Path.GetTempPath(),Guid.NewGuid()+Path.GetExtension(file.Path));
            try{Core.Cmd($"export {id} {temp}");await Windows.Storage.FileIO.WriteBytesAsync(file,await File.ReadAllBytesAsync(temp));Warn("Playlist exportada");}
            finally{File.Delete(temp);}
        }catch(Exception e){Warn(e.Message);}
    }
    int bookmark;
    static readonly System.Threading.SemaphoreSlim fileSlots=new(4);
    static async Task<JsonElement> FileQuery(object request){
        if(!await fileSlots.WaitAsync(300))throw new InvalidOperationException("Hay unidades que siguen sin responder. Intenta de nuevo más tarde.");
        async Task<JsonElement> Read(){
            try{return await Core.Query(request);}
            finally{fileSlots.Release();}
        }
        try{return await Read().WaitAsync(TimeSpan.FromSeconds(12));}
        catch(TimeoutException){throw new InvalidOperationException("La unidad tardó en responder. Comprueba la conexión o inicia WSL.");}
    }
    async void OpenPaths(string[] paths,bool append){
        try{
            var files=await FileQuery(new{op="expand",paths});
            if(!closing)Run(new{op=append?"append":"open",paths=files,expanded=true});
        }catch(Exception e){if(!closing)Warn(e.Message);}
    }
    async void RegisterRoot(string path){
        try{
            var resolved=await FileQuery(new{op="resolve-root",text=path});
            if(!closing&&Run(new{op="register-root",text=resolved.GetString()}))Go(page);
        }catch(Exception e){if(!closing)Warn(e.Message);}
    }
    async void AddRoot()
    {
        try{
            var pick=new FolderPicker();InitializeWithWindow.Initialize(pick,hwnd);pick.FileTypeFilter.Add("*");
            var root=await pick.PickSingleFolderAsync();if(root!=null)RegisterRoot(root.Path);
        }catch(Exception e){Warn(e.Message);}
    }
    static string FriendlyPath(string path)=>path.StartsWith(@"\\?\UNC\",StringComparison.OrdinalIgnoreCase)
        ?@"\\"+path[8..]:path.StartsWith(@"\\?\")?path[4..]:path;
    static string FolderName(string path){
        var name=Path.GetFileName(Path.TrimEndingDirectorySeparator(FriendlyPath(path)));
        return string.IsNullOrEmpty(name)?FriendlyPath(path):name;
    }
    void RootRows(){
        var roots=config.GetProperty("roots").EnumerateArray().Select(x=>x.ToString());
        Rows(roots.Where(p=>p.Contains(Search.Text,StringComparison.CurrentCultureIgnoreCase))
            .Select(path=>new MusicRow{Name=FolderName(path),Detail=FriendlyPath(path),Kind="root",Glyph="\uE8B7",Open=()=>OpenFolder(path)}));
    }
    async Task Browse(int rev)
    {
        if(page=="Carpetas"){
            Primary("+ Carpeta de música",AddRoot);
            Tool("Agregar ruta…",()=>Prompt("Carpeta local, de red o WSL","",RegisterRoot));
            Tool("Unidades",()=>OpenFolder(""));
            Tool("Escanear",()=>Cmd("scan"));
            RootRows();return;
        }
        Tool("Carpetas",()=>Go("Carpetas"));
        Tool("Ir a…",GotoPath);
        int target=bookmark;bookmark=0;
        browserItems.Clear();
        Heading.Text="Abriendo carpeta…";
        try{
            var data=await FileQuery(new{op="directory",text=folder,bookmark=target==0?(int?)null:target});
            if(closing||rev!=generation)return;
            browse=folder=data.S("path");
            Heading.Text=folder==""?"Unidades":FolderName(folder);
            ToolTipService.SetToolTip(Heading,FriendlyPath(folder));
            browserItems=data.GetProperty("items").EnumerateArray().ToList();
            if(folder.Length>0){
                Tool("+ Carpeta",()=>Prompt("Nueva carpeta dentro de la biblioteca","",name=>{
                    if(name.IndexOfAny(Path.GetInvalidFileNameChars())>=0||name is "." or ".."){Warn("Nombre inválido");return;}
                    if(Cmd("mkdir "+Path.Combine(browse,name)))OpenFolder(browse);
                }));
                Tool("Reproducir",()=>BrowserPlay(false));
            }
            BrowserRows();
            if(data.S("error")!="")Warn(data.S("error"));
        }catch(Exception e){
            if(closing||rev!=generation)return;
            Heading.Text="Carpeta no disponible";
            var sheet=Sheet();sheet.Children.Add(Label(e.Message));sheet.Children.Add(ButtonFor("Reintentar",()=>Go(page)));
        }
    }
    void GotoPath()=>Prompt("Ir a una ruta",FriendlyPath(browse),OpenFolder);
    void OpenFolder(string path){folder=path;Go("Explorador");}
    void BrowserRows()
    {
        Rows(browserItems.Where(b=>b.S("name").Contains(Search.Text,StringComparison.CurrentCultureIgnoreCase)).Select(b=>{
            string p=b.S("path");bool dir=b.S("kind")!="AudioFile";
            return new MusicRow{Kind=b.S("kind")=="ParentDir"?"parent":"file",Name=b.S("name"),End=dir?"":b.S("detail"),File=dir?"":p,Glyph=dir?"\uE8B7":"\uE8D6",Detail=FriendlyPath(p),Open=()=>{
                if(dir)OpenFolder(p);else OpenPaths(new[]{p},false);
            }};
        }));
    }
    void BrowserPlay(bool append)=>WithRow(r=>{if(r.Kind=="parent")r.Open?.Invoke();else OpenPaths(new[]{r.Detail},append);});
    void QueueView()
    {
        bool q=page=="Cola";
        Tool("Reproducir",()=>chosen?.Open?.Invoke());
        if(q){
            Tool("Mezclar",()=>{Shuffle();Go(page);});Tool("Repetir",Repeat);
        }
        Tool(q?"Historial":"Cola",()=>Go(q?"Historial":"Cola"));
        var data=Core.Get(q?"queue":"history").EnumerateArray().ToList();if(!q)data.Reverse();
        Rows(data.Select((x,i)=>EntryRow(x,i,q)),false,q);
    }
    void Replay(JsonElement x){
        if(x.I("track")>0)Cmd("track "+x.I("track"));else Run(new{op="open",paths=new[]{x.S("path")}});
    }
}
