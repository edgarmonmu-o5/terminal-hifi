using System.Globalization;
using Windows.System;
using Microsoft.UI.Xaml.Controls.Primitives;
namespace TerminalHiFi;
public sealed partial class MainWindow
{
    readonly string[] freq={"25","40","63","100","160","250","400","630","1k","1.6k","2.5k","4k","6.3k","10k","16k"};
    readonly Slider[] bands=new Slider[15];
    int selectedBand=8;
    void EqKey(VirtualKey k){
        switch(k){
            case VirtualKey.X:Run(new{op="eq"});Go(page);break;
            case VirtualKey.Number0:case VirtualKey.NumberPad0:Run(new{op="reset"});Go(page);break;
            case VirtualKey.Up:case VirtualKey.Down:bands[selectedBand].Value=Math.Clamp(bands[selectedBand].Value+(k==VirtualKey.Up?.5:-.5),-12,12);break;
            default:selectedBand=Math.Clamp(selectedBand+(k==VirtualKey.Left?-1:1),0,14);
                for(int i=0;i<15;i++)bands[i].Opacity=i==selectedBand?1:.68;break;
        }
    }
    static ComboBox Choice(IEnumerable<string> names,int index=0){
        var box=new ComboBox{MinWidth=110,MaxWidth=420,ItemsSource=names.ToList()};
        if(index>=0&&index<box.Items.Count)box.SelectedIndex=index;return box;
    }
    static NumberBox Number(string name,double value,double low,double high,double step=0.5)=>new(){
        Minimum=low,Maximum=high,Value=Math.Clamp(value,low,high),Header=name,SmallChange=step,Width=126,
        SpinButtonPlacementMode=NumberBoxSpinButtonPlacementMode.Compact
    };
    static string N(double d)=>d.ToString("0.###",CultureInfo.InvariantCulture);
    static StackPanel Line(params UIElement[] items){var r=Horizontal();foreach(var c in items)r.Children.Add(c);return r;}
    static ScrollViewer Pan(UIElement child)=>new(){Content=child,HorizontalScrollMode=ScrollMode.Enabled,HorizontalScrollBarVisibility=ScrollBarVisibility.Auto,VerticalScrollMode=ScrollMode.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Disabled};
    Action? syncOutputControls;
    void Output(StackPanel sheet){
        var devices=new List<JsonElement>();
        try { devices.AddRange(Core.Get("devices").EnumerateArray()); }
        catch(InvalidOperationException e){sheet.Children.Add(Label("Salida de audio no disponible · "+e.Message));}
        int active=devices.FindIndex(d=>d.S("id")==config.S("device"))+1;
        var selector=Choice(devices.Select(d=>d.S("name")).Prepend("Automático · seguir a Windows"),active);
        var toggle=new ToggleSwitch{OnContent="Bit-Perfect solicitado",OffContent="Automático · DSP de 64 bits",IsOn=config.B("bit_perfect")};
        // Keep the settings view in sync with a hot-plug or an exclusive
        // fallback. Programmatic updates must not send device commands.
        bool syncing=false;
        syncOutputControls=()=>{
            syncing=true;
            try{
                var id=state.S("device");
                if(id=="")selector.SelectedIndex=0;
                else if(selector.SelectedIndex<=0||devices[selector.SelectedIndex-1].S("id")!=id)
                    selector.SelectedIndex=devices.FindIndex(d=>d.S("id")==id)+1;
                toggle.IsOn=state.B("bit");
            }finally{syncing=false;}
        };
        selector.SelectionChanged+=(_,_)=>{
            if(syncing)return;
            int i=selector.SelectedIndex;
            if(i>=0&&Run(new{op="device",text=i==0?"":devices[i-1].S("id")})){
                state=Core.Get("state");
                syncOutputControls?.Invoke();
            }
        };
        toggle.Toggled+=(_,_)=>{if(!syncing)ChangeBit();};
        Section(sheet,"Dispositivo de salida",Pan(Line(selector,ButtonFor("Ruta de señal",Signal))),toggle,Label("En automático se utiliza la salida de Windows, incluidos audífonos Bluetooth. Activa Bit-Perfect para solicitar acceso exclusivo. El distintivo verde confirma la ruta.",13));
    }
    void Audio(){
        Tool("Analizar ReplayGain",()=>Run(new{op="analyze"}));Tool("Ayuda",()=>Go("Ayuda"));
        var sheet=Sheet();Output(sheet);
        var eq=config.GetProperty("eq");var db=eq.GetProperty("db");
        var strip=Horizontal(5);
        for(int i=0;i<15;i++){
            int index=i;var col=Stack(4);col.Width=45;
            var val=Label(N(db[i].GetDouble()),12);val.HorizontalAlignment=HorizontalAlignment.Center;
            var hz=Label(freq[i],12,true);hz.HorizontalAlignment=HorizontalAlignment.Center;
            var slider=new Slider{Minimum=-12,Maximum=12,Value=db[i].GetDouble(),StepFrequency=.5,Height=165,Orientation=Orientation.Vertical,HorizontalAlignment=HorizontalAlignment.Center,Opacity=i==selectedBand?1:.68};
            slider.ValueChanged+=(_,e)=>{selectedBand=index;val.Text=N(e.NewValue);Run(new{op="band",id=index,value=e.NewValue});};
            bands[i]=slider;col.Children.Add(val);col.Children.Add(slider);col.Children.Add(hz);strip.Children.Add(col);
        }
        var pre=Number("Preamp · dB",eq.GetProperty("preamp").GetDouble(),-36,18);
        var q=Number("Q",eq.GetProperty("q").GetDouble(),.05,50,.05);
        Section(sheet,"Ecualizador · 15 bandas",Pan(Line(ButtonFor(eq.B("enabled")&&!config.B("bit_perfect")?"Bypass · X":"Activar · X",()=>EqKey(VirtualKey.X)),
            ButtonFor("Restablecer · 0",()=>EqKey(VirtualKey.Number0)),ButtonFor("Plano",()=>{Cmd("flat");Go(page);}),
            ButtonFor("Importar AutoEq",()=>PickFile("apo",".txt")))),Pan(strip),
            Pan(Line(pre,q,ButtonFor("Aplicar",()=>{Cmd("preamp "+N(pre.Value));Cmd("q "+N(q.Value));}))));
        var filters=eq.GetProperty("filters");var slot=Choice(Enumerable.Range(1,20).Select(i=>"Filtro "+i));
        var kind=Choice(new[]{"Pico","Low shelf","High shelf"});
        var fc=Number("Frecuencia · Hz",1000,1,192000,1);var gain=Number("Nivel · dB",0,-36,24);var width=Number("Q",1,.05,50,.05);
        void ReadFilter(){
            if(slot.SelectedIndex<0)return;var f=filters[slot.SelectedIndex];
            double hz=f.GetProperty("hz").GetDouble();fc.Value=hz>0?hz:1000;
            gain.Value=f.GetProperty("db").GetDouble();double a=f.GetProperty("q").GetDouble();width.Value=a>0?a:1;
            kind.SelectedIndex=f.S("kind") switch{"LowShelf"=>1,"HighShelf"=>2,_=>0};
        }
        slot.SelectionChanged+=(_,_)=>ReadFilter();ReadFilter();
        void RefreshFilters(){filters=Core.Get("config").GetProperty("eq").GetProperty("filters");ReadFilter();}
        Section(sheet,"Ecualizador paramétrico",Line(slot,kind),Pan(Line(fc,gain,width)),Line(ButtonFor("Aplicar filtro",()=>{
            string type=new[]{"pk","ls","hs"}[kind.SelectedIndex];
            if(Cmd($"peq {slot.SelectedIndex+1} {type} {N(fc.Value)} {N(gain.Value)} {N(width.Value)}"))RefreshFilters();
        }),ButtonFor("Quitar filtro",()=>{Run(new{op="clear-filter",id=slot.SelectedIndex});RefreshFilters();})));
        var presets=Choice(config.GetProperty("presets").EnumerateObject().Select(p=>p.Name));
        void Profile(string op){if(presets.SelectedItem is string name&&Cmd(op+" "+name))Go(page);}
        Section(sheet,"Perfiles y comparación",Pan(Line(presets,ButtonFor("Cargar",()=>Profile("preset")),ButtonFor("Guardar como…",()=>Prompt("Nombre del preset","",name=>{if(Cmd("preset-save "+name))Go(page);})),ButtonFor("Eliminar",()=>Profile("preset-delete")))),
            Line(ButtonFor("Igualar y comparar",()=>Profile("ab")),ButtonFor("Alternar A/B",()=>{if(Cmd("ab"))Go(page);})));
        var cross=Number("Crossfeed",eq.GetProperty("crossfeed").GetDouble(),0,1,.05);
        var balance=Number("Balance L/R",eq.GetProperty("balance").GetDouble(),-1,1,.05);
        Section(sheet,"Audífonos y corrección",Pan(Line(cross,balance,ButtonFor("Aplicar",()=>{Cmd("crossfeed "+N(cross.Value));Cmd("balance "+N(balance.Value));}))),
            Line(ButtonFor("Cargar FIR WAV",()=>PickFile("fir",".wav")),ButtonFor("Desactivar FIR",()=>{Cmd("fir off");Go(page);})),Label(config.S("impulse"),12));
        var modes=new[]{"off","track","album"};var mode=Choice(new[]{"Apagado","Pista","Álbum"},Array.IndexOf(modes,config.S("replaygain")));
        var rg=Number("Preamp · dB",config.GetProperty("rg_preamp").GetDouble(),-15,15);
        var clip=new CheckBox{Content="Proteger picos",IsChecked=config.B("protect")};
        Section(sheet,"ReplayGain 2.0",Pan(Line(mode,rg,clip,ButtonFor("Aplicar",()=>{Run(new{op="replay",text=modes[mode.SelectedIndex],value=rg.Value,protect=clip.IsChecked==true});Go(page);}))));
    }
    void Settings(bool help){
        Tool("Preferencias",()=>Go("Configuración"));Tool("Ayuda",()=>Go("Ayuda"));
        var sheet=Sheet();
        if(help){Help(sheet);return;}
        var themes=new[]{"dark","midnight","system","light"};
        var theme=Choice(new[]{"Azul marino","Oscuro","Sistema","Claro"},Array.IndexOf(themes,config.S("theme")));
        var material=Choice(new[]{"Mica","Acrylic"},config.S("material")=="acrylic"?1:0);
        var alpha=new Slider{Header="Transparencia",Maximum=100,Value=config.GetProperty("transparency").GetDouble()*100};
        var last=new CheckBox{Content="Last.fm",IsChecked=config.B("lastfm")};
        var lb=new CheckBox{Content="ListenBrainz",IsChecked=config.B("listenbrainz")};
        var discord=new CheckBox{Content="Discord",IsChecked=config.B("discord")};
        void Save(){
            if(Run(new{op="settings",theme=themes[Math.Max(0,theme.SelectedIndex)],material=material.SelectedIndex==0?"mica":"acrylic",value=alpha.Value/100,lastfm=last.IsChecked==true,listenbrainz=lb.IsChecked==true,discord=discord.IsChecked==true})){
                config=Core.Get("config");ApplyTheme();Warn("Configuración guardada");
            }
        }
        Section(sheet,"Apariencia",Line(theme,material),alpha,ButtonFor("Guardar preferencias",Save));
        var roots=Stack();int i=0;
        foreach(var root in config.GetProperty("roots").EnumerateArray()){
            int index=++i;roots.Children.Add(Line(ButtonFor("Retirar",()=>{if(Cmd("unroot "+index))Go(page);}),Label(root.ToString(),13)));
        }
        Section(sheet,"Biblioteca local",Line(ButtonFor("Agregar carpeta",AddRoot),ButtonFor("Escanear",()=>Cmd("scan")),ButtonFor("Ver carpetas",()=>Go("Carpetas"))),roots);
        Output(sheet);
        Section(sheet,"Integraciones opcionales",Label("Al activarlas, compartirás artista y título con los servicios elegidos. Consulta Ayuda para configurar credenciales."),Line(last,lb,discord),ButtonFor("Guardar integraciones",Save));
    }
    void Help(StackPanel sheet){
        Section(sheet,"Reproducción y atajos",Label("Espacio   Reproducir o pausar      N / P   Siguiente / anterior\n← / →   Saltar 5 segundos      + / = / −   Volumen      M   Silencio\n↑ ↓ o K / J   Navegar por la cola      Re Pág / Av Pág   Saltar diez filas\nInicio / Fin   Extremos      Enter   Abrir o reproducir selección\nB   Bit-Perfect o DSP      R   Cambiar ReplayGain      A   Analizar pista\nT   Eventos o sondeo WASAPI      E   Ecualizador      F11   Pantalla completa\nF12   Abrir o cerrar el álbum      Q o Ctrl+C   Salir      Esc   Volver o salir desde Inicio\nLa portada determina el color del fondo y de la barra. Sin letra se centra la portada. El menú de tres puntos incluye el espectro y la ruta de señal. Los atajos se suspenden al escribir. Haz clic fuera del campo para volver a usarlos."));
        Section(sheet,"Explorador y paleta",Label("O o Tab abre o cierra el explorador. Usa 1 Música, 2 Escritorio, 3 Descargas, 4 carpeta actual y 5 unidades. G permite escribir una ruta y / filtra. ← o Retroceso sube un nivel. → o Enter abre. P o Espacio reproduce y E encola.\n\nL abre canciones. F2 abre la paleta. Prueba :help, :scan, :new Viaje, :new-collection Favoritos, :genre Rock y :stats. Usa los números mostrados en :search texto para :add 1 12, :assign 3 Favoritos o :play-next 12."));
        Section(sheet,"Biblioteca, género y estadísticas",Label("Agrega carpetas en Configuración. Cada minuto se buscan cambios. En Carpetas abre una raíz y pulsa + Carpeta para crear un directorio real. Colecciones agrupa álbumes sin mover archivos. En Playlists crea, renombra o elimina listas, agrega álbumes o canciones y cambia su orden. M3U y M3U8 admiten rutas locales. El buscador omite acentos y busca título, artista, álbum, género, colección, carpeta, año, formato, frecuencia y bits.\n\nLas hojas CUE dividen un archivo por INDEX 01. Coloca un .lrc del mismo nombre junto al audio. Haz clic en la portada para ver las letras. Inicio registra tiempo, pistas y días locales. En el calendario cada columna es una semana. Un cuadro vacío indica un día sin música. El tono se oscurece al escuchar más. La racha incluye días consecutivos hasta hoy o ayer. El historial se guarda en library.sqlite3. Se recupera en pausa la última sesión."));
        Section(sheet,"Volumen, Bluetooth y apariencia",Label("En Salida elige Automático para seguir el dispositivo predeterminado de Windows. El volumen es el de esa salida, incluso al detener la música. El botón Bit-Perfect bajo la portada solicita acceso exclusivo. Si el dispositivo lo rechaza, la reproducción vuelve al modo compartido. Con un DAC sin control físico, desactiva Bit-Perfect para ajustar el volumen.\n\nEn Configuración elige Oscuro y guarda las preferencias para atenuar el fondo sin perder los colores del álbum."));
        Section(sheet,"Cola y control remoto",Label("Haz clic derecho en una pista o un álbum para añadirlo a la cola, reproducirlo después o guardarlo en una lista. Arrastra filas en la vista completa de la cola. Mezcla por pista o álbum. Repite una pista o toda la cola. F2 admite :shuffle album 42 y :repeat all. En otra terminal usa terminal-hifi.exe --remote status, play, pause, stop, next, prev, queue, history, lyrics o search seguido de un texto. Los controles multimedia de Windows utilizan SMTC."));
        Section(sheet,"Ruta de señal y DSP",Label("Pulsa el distintivo del reproductor para ver origen, decodificación, procesamiento y salida. El verde confirma Bit-Perfect. WASAPI puede enviar DoP, que transporta DSD dentro de tramas PCM. ASIO nativo requiere un controlador compatible con DSD de 1 bit. La conversión a PCM permite aplicar efectos.\n\nE abre 15 bandas. ← → elige banda, ↑ ↓ cambia 0.5 dB, X alterna bypass y 0 restablece la curva. Reduce el preamp antes de realzar. Q controla el ancho. PEQ admite 20 filtros de pico o estante. Importa perfiles AutoEq / APO de texto paramétrico. Guarda presets y compara A/B con nivel aproximado. FIR acepta impulsos WAV de hasta 65 536 muestras a la frecuencia de salida. Crossfeed mezcla parte del canal opuesto. ReplayGain iguala volumen por pista o álbum. La protección reduce picos."));
        Section(sheet,"Privacidad y formatos",Label("El uso local no requiere cuenta. Para Last.fm configura LASTFM_API_KEY, LASTFM_SECRET y LASTFM_SESSION. ListenBrainz usa LISTENBRAINZ_TOKEN y Discord usa DISCORD_CLIENT_ID. Last.fm y ListenBrainz requieren curl. Para Opus, DST y WavPack instala FFmpeg y ffprobe, y para WavPack DSD también wvunpack. Las preferencias se guardan en %APPDATA%\\TerminalHiFi y el catálogo en %LOCALAPPDATA%\\TerminalHiFi."));
    }
}
