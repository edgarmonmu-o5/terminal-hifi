using Microsoft.Graphics.Canvas.Brushes;
using Microsoft.Graphics.Canvas.UI.Xaml;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using System.Numerics;
using Color = Windows.UI.Color;

namespace TerminalHiFi;

// RGB levels in display space. Limit bright covers before layering the
// translucent panels so the white controls also work over yellows and greens.
internal readonly record struct AlbumColors(Vector3 Canvas, Vector3 Glow, Vector3 Lower, Vector3 Highlight)
{
    internal static readonly AlbumColors Navy = new(
        new(10, 16, 34), new(28, 48, 84), new(12, 58, 77), new(103, 207, 255));

    static Vector3 Shade(Vector3 rgb, float ceiling)
    {
        float max = Math.Max(rgb.X, Math.Max(rgb.Y, rgb.Z));
        float luminance = Vector3.Dot(rgb, new(.213f,.715f,.072f));
        return rgb * (ceiling / Math.Max(38, Math.Max(max, luminance * 1.48f)));
    }

    internal static AlbumColors FromCover(Vector3 primary, Vector3 secondary)
    {
        if(Math.Max(primary.X,Math.Max(primary.Y,primary.Z))<42 &&
           Math.Max(primary.X,Math.Max(primary.Y,primary.Z))-Math.Min(primary.X,Math.Min(primary.Y,primary.Z))<22)
            return new(new(2,2,3),new(23,23,25),new(11,11,13),new(231,231,235));
        Vector3 body = Shade(primary, 76) + new Vector3(5, 6, 9);
        Vector3 glow = Shade(primary, 111) + new Vector3(6, 6, 7);
        Vector3 lower = Shade(Vector3.Lerp(primary, secondary, .54f), 95) + new Vector3(7, 5, 4);
        Vector3 highlight = Vector3.Lerp(Shade(primary, 255), new Vector3(255), .68f);
        return new(body, glow, lower, highlight);
    }

    internal static AlbumColors Blend(AlbumColors a, AlbumColors b, float t) => new(
        Vector3.Lerp(a.Canvas,b.Canvas,t), Vector3.Lerp(a.Glow,b.Glow,t),
        Vector3.Lerp(a.Lower,b.Lower,t), Vector3.Lerp(a.Highlight,b.Highlight,t));
}

public sealed partial class MainWindow
{
    readonly SolidColorBrush glass = Brush(Colors.Transparent);
    readonly SolidColorBrush panelGlass = Brush(Colors.Transparent);
    readonly SolidColorBrush deckGlass = Brush(Colors.Transparent);
    readonly SolidColorBrush edges = Brush(Colors.Transparent);
    SolidColorBrush Accent = null!;
    AlbumColors previousColors = AlbumColors.Navy, colors = AlbumColors.Navy, destination = AlbumColors.Navy;
    double transitionStart;
    bool dark => page=="Reproducción" || Root.ActualTheme==ElementTheme.Dark;
    static byte Channel(float v) => (byte)Math.Clamp(MathF.Round(v), 0, 255);
    static Color Paint(Vector3 rgb, float alpha=255) =>
        Color.FromArgb(Channel(alpha), Channel(rgb.X), Channel(rgb.Y), Channel(rgb.Z));

    void InitPalette()
    {
        Accent=(SolidColorBrush)Root.Resources["AlbumAccent"];
        BackdropHost.Background=glass;
        Rail.Background=SmallDeck.Background=Deck.Background=deckGlass;
        Panel.Background=panelGlass;
        Rail.BorderBrush=SmallDeck.BorderBrush=Panel.BorderBrush=Deck.BorderBrush=edges;
        // Shared brushes cover already materialized rows, sliders and charts.
        foreach(string key in new[]{"AccentFillColorDefaultBrush","SliderTrackValueFill","SliderThumbBackground",
            "SliderTrackValueFillPointerOver","SliderTrackValueFillPressed","ListViewItemSelectionIndicatorBrush"})
            Root.Resources[key]=Accent;
        ApplyTheme();
    }

    void ApplyTheme()
    {
        Root.RequestedTheme=config.S("theme") switch{
            "light"=>ElementTheme.Light, "system"=>ElementTheme.Default, _=>ElementTheme.Dark
        };
        SystemBackdrop=config.S("material")=="acrylic"?new DesktopAcrylicBackdrop():new MicaBackdrop();
        Surface();
    }

    void Surface()
    {
        float transparency=Math.Clamp(config.GetProperty("transparency").GetSingle(),0,1);
        bool expanded=page=="Reproducción";
        var paper=new Vector3(255);
        var baseColor=dark?colors.Canvas:Vector3.Lerp(colors.Glow,paper,.79f);
        var panelColor=dark?Vector3.Lerp(colors.Canvas,colors.Glow,.52f):paper;
        var barColor=dark?Vector3.Lerp(colors.Canvas,colors.Lower,.38f):Vector3.Lerp(colors.Lower,paper,.86f);
        if(dark&&!expanded&&config.S("theme")=="midnight"){
            baseColor=baseColor*.34f+new Vector3(5,6,9);
            panelColor=panelColor*.34f+new Vector3(14,15,18);
            barColor=barColor*.30f+new Vector3(12,13,17);
        }
        // Let the cover light the centre of the window. Keep the edges
        // darker to separate the translucent navigation and player panels.
        bool navy=dark&&!expanded&&config.S("theme")!="midnight";
        if(navy)baseColor=baseColor*.52f+new Vector3(4,5,9);
        glass.Color=Paint(baseColor,255-transparency*97);
        panelGlass.Color=Paint(panelColor,(navy?162:215)-transparency*(navy?112:160));
        deckGlass.Color=Paint(barColor,(navy?178:244)-transparency*(navy?110:142));
        edges.Color=Paint(dark?colors.Highlight:colors.Canvas,42);
        Accent.Color=Paint(dark?colors.Highlight:colors.Canvas);
        Play.Foreground=Brush(dark?Colors.Black:Colors.White);
        if(AppWindowTitleBar.IsCustomizationSupported()){
            var title=AppWindow.TitleBar;
            title.ButtonBackgroundColor=Colors.Transparent;
            title.ForegroundColor=title.ButtonForegroundColor=dark?Colors.White:Colors.Black;
        }
        Wash.Opacity=expanded?1:config.S("theme")=="midnight"?.26:.72;
        Wash.Invalidate();
    }

    static Vector3 ReadRgb(JsonElement value) =>
        new(value[0].GetSingle(),value[1].GetSingle(),value[2].GetSingle());

    static AlbumColors? ColorsFor(JsonElement snapshot, bool active)
    {
        if(!active||snapshot.S("path").Length==0)return AlbumColors.Navy;
        // A pending cover is not a missing cover. Don't flash blue between
        // consecutive tracks of the same album.
        if(snapshot.B("coverPending"))return null;
        if(!snapshot.TryGetProperty("tint",out var tint)||tint.ValueKind!=JsonValueKind.Array)
            return AlbumColors.Navy;
        var primary=ReadRgb(tint);
        var secondary=snapshot.TryGetProperty("undertone",out var other)&&other.ValueKind==JsonValueKind.Array
            ?ReadRgb(other):primary;
        return AlbumColors.FromCover(primary,secondary);
    }

    void SetPalette(AlbumColors? value)
    {
        if(value is not AlbumColors next||destination==next)return;
        previousColors=colors;
        destination=next;
        transitionStart=wall.Elapsed.TotalSeconds;
    }

    void AnimatePalette()
    {
        if(colors!=destination){
            float t=Math.Clamp((float)((wall.Elapsed.TotalSeconds-transitionStart)/.68),0,1);
            colors=t>=1?destination:AlbumColors.Blend(previousColors,destination,t*t*(3-2*t));
            Surface();
        }else if(frame[70]==2&&cycle%4==0)Wash.Invalidate();
    }

    void DrawWash(CanvasControl sender,CanvasDrawEventArgs args)
    {
        float w=(float)sender.ActualWidth,h=(float)sender.ActualHeight;
        if(w<=0||h<=0)return;
        float phase=(float)(wall.Elapsed.TotalSeconds*.095);
        void Pool(Vector3 rgb,float alpha,float x,float y,float radius)
        {
            var start=Paint(rgb,alpha*(dark?1:.24f));
            using var glow=new CanvasRadialGradientBrush(sender,start,Paint(rgb,0)){
                Center=new Vector2(w*x,h*y),RadiusX=w*radius,RadiusY=h*radius
            };
            args.DrawingSession.FillRectangle(0,0,w,h,glow);
        }
        if(dark&&page!="Reproducción"){
            Pool(colors.Glow,210,.62f+.08f*MathF.Cos(phase),.25f,.49f);
            Pool(colors.Lower,200,.23f+.07f*MathF.Sin(phase),.84f,.54f);
            return;
        }
        Pool(colors.Glow,185,.54f+.09f*MathF.Cos(phase),.16f,1.04f);
        Pool(colors.Lower,176,.30f+.06f*MathF.Sin(phase),.88f,.62f);
    }
}
