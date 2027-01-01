using System.IO;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    async Task Capture(string name)
    {
        Root.UpdateLayout();
        var bitmap=new RenderTargetBitmap();
        await bitmap.RenderAsync(Root);
        var buffer=await bitmap.GetPixelsAsync();
        var data=new byte[(int)buffer.Length];
        using(var source=DataReader.FromBuffer(buffer))source.ReadBytes(data);
        using var stream=new InMemoryRandomAccessStream();
        var encoder=await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId,stream);
        encoder.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore,
            (uint)bitmap.PixelWidth,(uint)bitmap.PixelHeight,96,96,data);
        await encoder.FlushAsync();
        using var input=new DataReader(stream.GetInputStreamAt(0));
        uint length=await input.LoadAsync((uint)stream.Size);
        var png=new byte[(int)length];
        input.ReadBytes(png);
        File.WriteAllBytes(Path.Combine(Environment.GetEnvironmentVariable("THFI_CAPTURES")!,name+".png"),png);
        App.Trace($"{name}: {bitmap.PixelWidth}x{bitmap.PixelHeight}, {length} B, {Song.Text}, {Clock.Text}, {Status.Text}");
    }

    async Task Shoot()
    {
        await openingPage;
        await Task.Delay(500);
        AppWindow.Resize(new Windows.Graphics.SizeInt32(1280,861));
        Core.Cmd("root "+Environment.GetEnvironmentVariable("THFI_MEDIA"));
        JsonElement items=default;
        for(int i=0;i<100;i++){
            await Task.Delay(220);
            items=await Core.Query(new{op="search",text=""});
            if(items.GetArrayLength()>=80&&frame[75]==0)break;
            if(i==55&&items.GetArrayLength()==0)Core.Cmd("scan");
        }
        App.Trace("Pistas: "+items.GetArrayLength());
        async Task ViewPage(string view,string name,int delay=1600){
            Go(view);await openingPage;await Task.Delay(delay);await Capture(name);
        }
        async Task PlayDemo(string title,int sec){
            var tracks=items.EnumerateArray().ToArray();
            int Id(string t)=>tracks.First(x=>x.GetProperty("source").S("title")==t).I("id");
            var ids=new[]{title,"Eclipse","Mar adentro","La ventana","A contraluz","Línea de costa","Días de lluvia","Los márgenes","Doble reflejo","Resonancias","Ruta sur"}.Distinct().Select(Id).ToArray();
            Core.Call(new{op="playIds",ids});
            await Task.Delay(1300);
            Core.Call(new{op="seek",value=sec});
            await Task.Delay(1700);
        }
        await PlayDemo("Mar adentro",61);
        Core.Cmd("preamp -4");
        var gains=new double[]{3,3.5,3,2,0.5,-1,-1.5,-1,0,1.5,2.5,3.5,3,2,1};
        for(int i=0;i<gains.Length;i++)Core.Call(new{op="band",id=i,value=gains[i]});
        Go("Audio y DSP");
        await openingPage;
        await Task.Delay(1100);
        if(View.Children[0] is ScrollViewer pane && pane.Content is StackPanel sheet) {
            var eq=(Border)sheet.Children[1];
            var position=eq.TransformToVisual(sheet).TransformPoint(new Windows.Foundation.Point(0,0));
            pane.ChangeView(null,position.Y,null,true);
            await Task.Delay(1100);
            await Capture("bandas");
        }
        // Render the same window content at a larger desktop size on the virtual display.
        Root.HorizontalAlignment=HorizontalAlignment.Left;
        Root.VerticalAlignment=VerticalAlignment.Top;
        Root.Width=1250;Root.Height=807;
        await Task.Delay(700);
        await ViewPage("Álbumes","albumes",4000);
        await ViewPage("Canciones","canciones",2500);
        Root.Height=965;
        await ViewPage("Audio y DSP","audio");
        Root.Height=830;
        await PlayDemo("La ventana",65);
        await ViewPage("Reproducción","letras");
        await PlayDemo("Eclipse",74);
        await ViewPage("Reproducción","ampliada");
        await ViewPage("Inicio","actividad");
    }
}
