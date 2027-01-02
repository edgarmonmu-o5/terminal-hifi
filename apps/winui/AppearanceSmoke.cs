namespace TerminalHiFi;

public sealed partial class MainWindow
{
    // Only used by the isolated Windows build check. The test data contain
    // neither library paths nor user artwork.
    async Task CheckAppearance()
    {
        timer.Stop();
        if(Intensity(0,100)!=0||Intensity(1,100)!=1||Intensity(100,100)!=4||
            FirstMonday(new DateTime(2028,2,29)).DayOfWeek!=DayOfWeek.Monday)
            throw new InvalidOperationException("Escala del calendario");
        foreach(var kind in new[]{"track","album","queue","playlist"}){
            var menu=ActionsFor(new ListView(),new MusicRow{Kind=kind,Album=1,Id=1});
            if(menu==null||menu.Items.Count<3)throw new InvalidOperationException("Menú contextual "+kind);
        }
        // Simulate the same frame read on an idle endpoint without writing to Windows.
        frame[71]=.37f;volumeEdit=-1;
        SyncVolume();
        if(Volume.Value!=37||SmallVolume.Value!=37||NowVolume.Value!=37||Percent.Text!="37%")
            throw new InvalidOperationException("Volumen en reposo");
        Side(1);Side(2);Side(0);
        Go("Reproducción");
        await openingPage;
        var green=JsonSerializer.SerializeToElement(new {
            path="test.flac", tint=new[]{26,161,61}, undertone=new[]{54,145,89}
        });
        var missing=JsonSerializer.SerializeToElement(new {path="test.flac"});
        if(ColorsFor(green,false)!=AlbumColors.Navy||ColorsFor(missing,true)!=AlbumColors.Navy)
            throw new InvalidOperationException("El color de otro álbum permanece sin portada");
        SetPalette(ColorsFor(green,true));
        transitionStart-=1;
        AnimatePalette();
        if(glass.Color.G<=glass.Color.R || deckGlass.Color.G<=deckGlass.Color.B ||
           panelGlass.Color.G<=panelGlass.Color.B || glass.Color.A==255 || deckGlass.Color.A==255)
            throw new InvalidOperationException("La paleta o la transparencia no alcanzan la ventana");
        SetLyrics(Array.Empty<string>(),"[ar:Artista]\n[al:Disco]");
        await Task.Delay(320);
        Immersive.UpdateLayout();
        var center=Focal.TransformToVisual(Immersive).TransformPoint(new Windows.Foundation.Point(Focal.ActualWidth/2,0));
        if(Verse.Visibility!=Visibility.Collapsed||Focal.ActualWidth<100||
            Math.Abs(center.X-Immersive.ActualWidth/2)>20||Deck.Visibility!=Visibility.Collapsed)
            throw new InvalidOperationException($"Portada descentrada · {center.X} en {Immersive.ActualWidth}");
        SetLyrics(new[]{"Primera línea","Segunda línea"},"");
        if(Verse.Visibility!=Visibility.Visible||Verse.Items.Count!=2)
            throw new InvalidOperationException("Letra sincronizada");
        SetLyrics(Array.Empty<string>(),"Texto sin tiempos");
        if(Verse.Visibility!=Visibility.Visible)throw new InvalidOperationException("Letra sin tiempos");
        SetLyrics(new[]{" ",""},"");
        if(Verse.Visibility!=Visibility.Collapsed||NowWords.Visibility!=Visibility.Collapsed)
            throw new InvalidOperationException("Letra vacía");
        SetPalette(ColorsFor(missing,true));
        transitionStart-=1;
        AnimatePalette();
        if(colors!=AlbumColors.Navy)throw new InvalidOperationException("Restablecer azul marino");
        App.Trace("Paleta, transparencia, centrado de portada y letras correctos");
    }
}
