using Microsoft.UI.Xaml.Controls.Primitives;
using System.IO;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    static void Option(MenuFlyout flyout,string caption,Action action){
        var item=new MenuFlyoutItem{Text=caption};
        item.Click+=(_,_)=>action();
        flyout.Items.Add(item);
    }
    static void Divider(MenuFlyout flyout)=>flyout.Items.Add(new MenuFlyoutSeparator());
    void Primary(string text,Action action){
        var b=ButtonFor(text,action);
        b.Background=Accent;b.Foreground=Brush(Microsoft.UI.Colors.Black);
        b.FontWeight=Microsoft.UI.Text.FontWeights.SemiBold;
        b.BorderThickness=new Thickness(0);
        if(!dark)b.Foreground=Brush(Microsoft.UI.Colors.White);
        Tools.Children.Add(b);
    }
    // Recycled containers must never keep actions bound to a previous row.
    async void LoadContainer(ListViewBase owner,ContainerContentChangingEventArgs e){
        var container=e.ItemContainer;
        container.ContextFlyout=null;
        if(e.InRecycleQueue||e.Item is not MusicRow r)return;
        container.ContextFlyout=ActionsFor(owner,r);
        if(r.Loading||r.File=="")return;
        r.Loading=true;
        r.Art=await Art(r.File);
    }
    MusicRow EntryRow(JsonElement x,int index,bool queue){
        string title=x.S("display_label"),by="";
        var source=x.GetProperty("source");
        if(source.S("title").Length>0){title=source.S("title");by=source.S("artist");}
        else if(title.IndexOf(" — ",StringComparison.Ordinal) is int at && at>0){by=title[..at];title=title[(at+3)..];}
        return new MusicRow{Id=index,Name=title,Detail=by,File=x.S("path"),Kind=queue?"queue":"recent",
            Track=x.I("track"),Album=x.I("album"),Entry=source.S("entry"),Open=()=>{
                if(queue){int n=FindQueueEntry(source.S("entry"));if(n>=0)Run(new{op="select",id=n});}
                else Replay(x);
            }};
    }
    int FindQueueEntry(string key)=>Core.Get("queue").EnumerateArray().ToList().FindIndex(x=>x.GetProperty("source").S("entry")==key);
    MenuFlyout? ActionsFor(ListViewBase owner, MusicRow r){
        var menu=new MenuFlyout();
        void Add(string label,Action act)=>Option(menu,label,act);
        void Open()=>r.Open?.Invoke();
        void Enqueue(bool album,bool next){
            string cmd=album?(next?"next-album":"enqueue-album"):(next?"play-next":"enqueue");
            int id=album?r.Album:r.Kind=="recent"?r.Track:r.Id;
            if(Cmd($"{cmd} {id}")){
                queueKey="";
                Warn(next?"Se reproducirá a continuación":"Agregado a la cola");
            }
        }
        if(r.Kind=="queue"){
            void Modify(bool next){
                int i=FindQueueEntry(r.Entry);
                if(i<0)return;
                if(next?Run(new{op="queue-next",id=i}):Cmd($"qremove {i+1}")){
                    queueKey="";
                    if(page=="Cola")Go(page);
                }
            }
            Add("Reproducir",Open);
            Add("Reproducir a continuación",()=>Modify(true));
            if(r.Track>0)Add("Agregar a playlist…",()=>AddToList(new MusicRow{Id=r.Track},false));
            Divider(menu);Add("Quitar de la cola",()=>Modify(false));
        }else if(r.Kind=="album"){
            Add("Abrir álbum",Open);
            Add("Reproducir álbum",()=>Cmd($"play-album {r.Album}"));
            Add("Reproducir a continuación",()=>Enqueue(true,true));
            Add("Agregar álbum a la cola",()=>Enqueue(true,false));
            Divider(menu);
            Add("Agregar a playlist…",()=>AddToList(r,true));
            Add("Asignar a colección…",()=>Assign(r.Album));
        }else if(r.Kind=="track"||r.Kind=="recent"){
            Add("Reproducir",Open);
            if(r.Kind=="recent"&&r.Track<=0){
                Add("Agregar a la cola",()=>Run(new{op="append",paths=new[]{r.File}}));
                return menu;
            }
            Add("Reproducir a continuación",()=>Enqueue(false,true));
            Add("Agregar a la cola",()=>Enqueue(false,false));
            Add("Agregar a playlist…",()=>AddToList(r.Kind=="recent"?new MusicRow{Id=r.Track}:r,false));
            if(r.Album>0){
                Divider(menu);
                Add("Abrir álbum",()=>{album=r.Album;Go("Álbum");});
                Add("Agregar álbum a la cola",()=>Enqueue(true,false));
                Add("Agregar álbum a playlist…",()=>AddToList(r,true));
                Add("Asignar álbum a colección…",()=>Assign(r.Album));
            }
            if(r.Kind=="track"&&Search.Text==""){
                if(page=="Colección")Add("Quitar álbum de la colección",()=>RemoveAlbum(r.Album));
                if(page=="Lista"){
                    void Move(int step){owner.SelectedIndex=owner.Items.IndexOf(r);MoveList(step);}
                    Divider(menu);
                    Add("Subir",()=>Move(-1));Add("Bajar",()=>Move(1));
                    Add("Quitar de la playlist",()=>{int at=owner.Items.IndexOf(r);if(at>=0&&Cmd($"remove {playlist} {at+1}"))Go("Lista");});
                }
            }
        }else if(r.Kind=="playlist"){
            Add("Abrir",Open);Add("Reproducir lista",()=>Cmd($"play-list {r.Id}"));
            Add("Renombrar…",()=>Prompt("Nuevo nombre",r.Name,n=>{if(Cmd($"rename {r.Id} {n}"))Go(page);}));
            Add("Exportar…",()=>SaveList(r.Id));
            Divider(menu);
            Add("Eliminar playlist…",async ()=>{if(await Ask("Eliminar playlist",r.Name,"Eliminar")&&Cmd($"delete {r.Id}"))Go(page);});
        }else if(r.Kind=="file"){
            Add("Abrir",Open);
            Add("Agregar a la cola",()=>Run(new{op="append",paths=new[]{r.Detail}}));
        }else return null;
        return menu;
    }

    static List<MusicRow> AlbumRows(IEnumerable<JsonElement> items,Action<int> open)=>
        items.GroupBy(t=>t.I("album_id")).Select(g=>{
            var t=g.First();var s=t.GetProperty("source");
            return new MusicRow{Kind="album",Album=g.Key,Name=s.S("album") is {Length:>0} a?a:"Sin álbum",
                Detail=t.S("album_artist")+" · "+g.Count()+" pistas",File=s.S("path"),Open=()=>open(g.Key)};
        }).ToList();
    void AlbumShelf(List<JsonElement> tracks){
        var shelf=new ListView{Background=Brush(Microsoft.UI.Colors.Transparent),Height=220,
            SelectionMode=ListViewSelectionMode.None,IsItemClickEnabled=true,
            ItemTemplate=(DataTemplate)Root.Resources["AlbumTile"],ItemsPanel=(ItemsPanelTemplate)Root.Resources["Sideways"]};
        ScrollViewer.SetHorizontalScrollMode(shelf,ScrollMode.Enabled);
        ScrollViewer.SetVerticalScrollMode(shelf,ScrollMode.Disabled);
        ScrollViewer.SetHorizontalScrollBarVisibility(shelf,ScrollBarVisibility.Auto);
        ScrollViewer.SetVerticalScrollBarVisibility(shelf,ScrollBarVisibility.Disabled);
        shelf.ContainerContentChanging+=LoadContainer;
        shelf.ItemClick+=(_,e)=>((MusicRow)e.ClickedItem).Open?.Invoke();
        shelf.ItemsSource=AlbumRows(tracks,id=>{album=id;Go("Álbum");});
        Shelf.Children.Add(shelf);
    }
    void ResetCatalog(){
        trackList=null;
        Shelf.Children.Clear();
        Shelf.Visibility=Columns.Visibility=Visibility.Collapsed;
        CountLabel.Text="";
    }
}
