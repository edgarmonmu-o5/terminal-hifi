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
    public int Id,Album;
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
    string folder="",browse="",genre="",artist="";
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
        parent.Children.Add(new Border{CornerRadius=new CornerRadius(14),Background=Brush(Ink(23,132,148,150)),Padding=new Thickness(18),Child=inner});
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
        list=view;view.ItemsSource=items;view.SelectionMode=ListViewSelectionMode.Single;
        view.ItemTemplate=(DataTemplate)Root.Resources[tiles?"AlbumTile":"SongRow"];
        view.ContainerContentChanging+=async (_,e)=>{
            if(e.InRecycleQueue||e.Item is not MusicRow r||r.Loading||r.File=="")return;
            r.Loading=true;r.Art=await Art(r.File);
        };
        view.DoubleTapped+=(_,_)=>chosen?.Open?.Invoke();
        if(tiles){view.IsItemClickEnabled=true;view.ItemClick+=(_,e)=>((MusicRow)e.ClickedItem).Open?.Invoke();}
        if(reorder){
            view.CanReorderItems=true;view.CanDragItems=true;view.AllowDrop=true;
            view.DragItemsCompleted+=(_,e)=>{
                if(e.Items.FirstOrDefault() is not MusicRow moved)return;
                int from=moved.Id,to=items.IndexOf(moved);
                if(to>=0&&from!=to){Cmd($"qmove {from+1} {to+1}");Go("Cola");}
            };
        }
        view.SelectedIndex=page=="Cola"?Math.Clamp((int)frame[74],0,items.Count-1):0;
        View.Children.Add(view);Reveal(view);
    }
    void Go(string targetPage)
    {
        if(closing)return;
        if(page!=targetPage){previous=page==""?"Inicio":page;page=targetPage;}
        if(page!="Paleta")Run(new{op="dismiss"});
        generation++;filterRevision++;
        navSync=true;Nav.SelectedIndex=Array.IndexOf(pages,page);navSync=false;
        changingText=true;Search.Text=page=="Paleta"?":":"";changingText=false;
        Search.PlaceholderText=page switch{"Paleta"=>"Escribe :help","Explorador"=>"Filtrar carpeta",_=>"Buscar música"};
        Search.Visibility=page=="Reproducción"?Visibility.Collapsed:Visibility.Visible;
        Back.Visibility=page=="Inicio"?Visibility.Collapsed:Visibility.Visible;
        Sidebar(page!="Reproducción"&&Root.ActualWidth>=940);
        Heading.Text=page;Tools.Children.Clear();list=null;lyricsKey="";lyricsList=null;
        spectrum?.RemoveFromVisualTree();spectrum=null;View.Children.Clear();openingPage=OpenPage(generation);
    }
    async Task OpenPage(int rev)
    {
        try{
            config=Core.Get("config");
            if(Root.ActualWidth<940&&page!="Reproducción")Tool("Menú",Menu);
            switch(page){
             case "Inicio":await Home(rev);break;
             case "Actividad":var activity=await Core.Query(new{op="stats"});if(rev==generation)Rows(activity.GetProperty("days").EnumerateArray().Select(x=>new MusicRow{Name=x.S("day"),Detail=x.S("tracks")+" pistas",End=Core.Clock(x.GetProperty("ms").GetDouble()/1000)}));break;
             case "Playlists":case "Colecciones":await Groups(rev);break;
             case "Carpetas":case "Explorador":Browse();break;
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
        menu.ShowAt(Tools);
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
            int rev=++generation;Heading.Text="Resultados";Tools.Children.Clear();list=null;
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
        return new MusicRow{Name=(t.B("available")?"":"× ")+(s.S("title") is {Length:>0} title?title:Path.GetFileName(path)),
         Detail=string.Join("   ·   ",new[]{s.S("artist"),s.S("album"),t.S("genre"),t.S("format")}.Where(x=>x.Length>0)),
         End=Core.Clock(t.I("duration_ms")/1000d),File=path,Id=t.I("id"),Album=t.I("album_id"),Open=action};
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
            Rows(tracks.GroupBy(t=>t.I("album_id")).Select(g=>{
                var t=g.First();var source=t.GetProperty("source");
                return new MusicRow{Name=source.S("album"),Detail=t.S("album_artist")+" · "+g.Count()+" pistas",File=source.S("path"),Open=()=>{album=g.Key;Go("Álbum");}};
            }),true);return;
        }
        if(text==""&&page=="Artistas"){
            Rows(tracks.GroupBy(t=>t.GetProperty("source").S("artist")).OrderBy(g=>g.Key).Select(g=>new MusicRow{Name=g.Key.Length>0?g.Key:"Sin artista",Detail=$"{g.Count()} pistas",File=g.First().GetProperty("source").S("path"),Open=()=>{artist=g.Key;Go("Artista");}}));return;
        }
        if(text==""&&page=="Artista"){Heading.Text=artist;tracks.RemoveAll(t=>t.GetProperty("source").S("artist")!=artist);}
        if(op=="album"&&tracks.Count!=0)Heading.Text=tracks[0].GetProperty("source").S("album");
        if(op=="genre")Heading.Text=genre;
        Tool("Reproducir",()=>WithRow(r=>r.Open?.Invoke()));
        Tool("Todo",()=>{if(op=="list")Cmd($"play-list {id}");else Run(new{op="playIds",ids=tracks.Where(t=>t.B("available")).Select(t=>t.I("id"))});});
        Tool("Siguiente",()=>WithRow(r=>Cmd($"play-next {r.Id}")));
        Tool("+ Cola",()=>WithRow(r=>Cmd($"enqueue {r.Id}")));
        Tool("+ Playlist",()=>WithRow(r=>AddToList(r,false)));
        Tool("+ Álbum a lista",()=>WithRow(r=>AddToList(r,true)));
        Tool("+ Colección",()=>WithRow(r=>Assign(r.Album)));
        if(op=="collection")Tool("Quitar álbum",()=>WithRow(r=>RemoveAlbum(r.Album)));
        if(op=="list"){
            Tool("Subir",()=>MoveList(-1));Tool("Bajar",()=>MoveList(1));
            Tool("Quitar",()=>WithRow(_=>{if(Cmd($"remove {playlist} {list!.SelectedIndex+1}"))Go("Lista");}));
        }
        Rows(tracks.Select((t,index)=>SongRowFor(t,()=>{
            if(op=="list")Run(new{op="list-play",list=playlist,id=index});
            else Run(new{op="playIds",ids=tracks.Skip(index).Where(x=>x.B("available")).Select(x=>x.I("id"))});
        })));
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
            Tool("Renombrar",()=>WithRow(r=>Prompt("Nuevo nombre",r.Name,n=>{if(Cmd($"rename {r.Id} {n}"))Go(page);})));
            Tool("Eliminar",()=>WithRow(async r=>{if(await Ask("Eliminar playlist",r.Name,"Eliminar")&&Cmd($"delete {r.Id}"))Go(page);}));
            Tool("Importar",()=>PickFile("import",".m3u",".m3u8"));
            Tool("Exportar",()=>WithRow(r=>SaveList(r.Id)));
        }
        var data=await Core.Query(new{op=lists?"lists":"collections"});if(rev!=generation)return;
        Rows(data.EnumerateArray().Select(x=>new MusicRow{Name=x[1].ToString(),Id=x[0].GetInt32(),Glyph=lists?"\uE8FD":"\uE8B7",Open=()=>{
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
    async void AddRoot()
    {
        try{
            var pick=new FolderPicker();InitializeWithWindow.Initialize(pick,hwnd);pick.FileTypeFilter.Add("*");
            var root=await pick.PickSingleFolderAsync();if(root!=null&&Cmd("root "+root.Path))Go(page);
        }catch(Exception e){Warn(e.Message);}
    }
    void RootRows(){
        var roots=config.GetProperty("roots").EnumerateArray().Select(x=>x.ToString());
        Rows(roots.Where(p=>p.Contains(Search.Text,StringComparison.CurrentCultureIgnoreCase))
            .Select(path=>new MusicRow{Name=path,Detail=path,Glyph="\uE8B7",Open=()=>OpenFolder(path)}));
    }
    void Browse()
    {
        Tool("+ Raíz",AddRoot);
        Tool("Raíces",()=>{folder="";Go("Carpetas");});
        if(page=="Carpetas"){
            Tool("Abrir",()=>chosen?.Open?.Invoke());Tool("Escanear",()=>Cmd("scan"));
            RootRows();return;
        }
        Tool("+ Carpeta",()=>Prompt("Nueva carpeta dentro de la biblioteca","",name=>{
            if(name.IndexOfAny(Path.GetInvalidFileNameChars())>=0||name is "." or ".."){Warn("Nombre inválido");return;}
            if(Cmd("mkdir "+Path.Combine(browse,name)))OpenFolder(browse);
        }));
        Tool("Reproducir",()=>BrowserPlay(false));Tool("+ Cola",()=>BrowserPlay(true));
        Tool("Ir a…",GotoPath);LoadFolder(Core.Call(new{op="browser",text=folder}));
    }
    void GotoPath()=>Prompt("Ir a una ruta",browse,OpenFolder);
    void OpenFolder(string path){folder=path;Go("Explorador");}
    void LoadFolder(JsonElement data){
        browse=folder=data.S("path");Heading.Text=folder==""?"Unidades":folder;
        browserItems=data.GetProperty("items").EnumerateArray().ToList();BrowserRows();
        if(data.S("error")!="")Warn(data.S("error"));
    }
    void BrowserRows()
    {
        Rows(browserItems.Where(b=>b.S("name").Contains(Search.Text,StringComparison.CurrentCultureIgnoreCase)).Select(b=>{
            string p=b.S("path");bool dir=b.S("kind")!="AudioFile";
            return new MusicRow{Name=b.S("name"),End=b.S("detail"),File=dir?"":p,Glyph=dir?"\uE8B7":"\uE8D6",Detail=p,Open=()=>{
                if(dir)OpenFolder(p);else Run(new{op="open",paths=new[]{p}});
            }};
        }));
    }
    void BrowserPlay(bool append)=>WithRow(r=>Run(new{op=append?"append":"open",paths=new[]{r.Detail}}));
    void QueueView()
    {
        bool q=page=="Cola";
        Tool("Reproducir",()=>chosen?.Open?.Invoke());
        if(q){
            Tool("Reproducir siguiente",()=>WithRow(r=>{if(Run(new{op="queue-next",id=r.Id}))Go(page);}));
            Tool("Quitar",()=>WithRow(r=>{if(Cmd($"qremove {r.Id+1}"))Go(page);}));
            Tool("Mezclar",()=>{Shuffle();Go(page);});Tool("Repetir",Repeat);
        }
        Tool(q?"Historial":"Cola",()=>Go(q?"Historial":"Cola"));
        var data=Core.Get(q?"queue":"history").EnumerateArray().ToList();if(!q)data.Reverse();
        Rows(data.Select((x,i)=>new MusicRow{Id=i,Name=x.S("display_label"),Detail=x.S("path"),File=x.S("path"),End=q&&i==(int)frame[74]?"●":(i+1).ToString(),Open=()=>{
            if(q)Run(new{op="select",id=i});else Replay(x);
        }}),false,q);
    }
    void Replay(JsonElement x){
        if(x.I("track")>0)Cmd("track "+x.I("track"));else Run(new{op="open",paths=new[]{x.S("path")}});
    }
}
