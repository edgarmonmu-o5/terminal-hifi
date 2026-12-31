using Microsoft.UI.Xaml.Markup;
using System.IO;

namespace TerminalHiFi;

public sealed partial class MainWindow
{
    // Keep the shell in the assembly for an unpackaged, relocatable build.
    // Only the application's own XAML is loaded, never library or user data.
    Grid Root=null!;
    Grid BackdropHost=null!;
    Grid Body=null!;
    ColumnDefinition Pane=null!;
    Grid Rail=null!;
    ListView Nav=null!;
    Grid MeterHost=null!;
    Button Prefs=null!;
    Border Panel=null!;
    Button Back=null!;
    TextBlock Heading=null!;
    TextBox Search=null!;
    Button Palette=null!;
    StackPanel Tools=null!;
    Grid View=null!;
    TextBlock Status=null!;
    Border Deck=null!;
    Button ExpandArt=null!;
    Image Cover=null!;
    TextBlock Song=null!;
    TextBlock Artist=null!;
    TextBlock Format=null!;
    Button Badge=null!;
    Button Mix=null!;
    Button Prev=null!;
    Button Play=null!;
    Button Next=null!;
    Button Loop=null!;
    TextBlock Clock=null!;
    Slider Progress=null!;
    TextBlock Duration=null!;
    Button Mute=null!;
    Slider Volume=null!;
    Button Stop=null!;
    Button Queue=null!;
    Button Words=null!;
    Button Eq=null!;
    Button Expand=null!;

    void LoadLayout()
    {
        using var file = typeof(MainWindow).Assembly
            .GetManifestResourceStream("TerminalHiFi.MainWindow.xaml")
            ?? throw new FileNotFoundException("MainWindow.xaml");
        using var reader = new StreamReader(file);
        Root = (Grid)XamlReader.Load(reader.ReadToEnd());
        Content = Root;
        T Find<T>(string name) where T : class =>
            Root.FindName(name) as T ?? throw new InvalidDataException(name);
        BackdropHost=Find<Grid>(nameof(BackdropHost));
        Body=Find<Grid>(nameof(Body));
        Pane=Find<ColumnDefinition>(nameof(Pane));
        Rail=Find<Grid>(nameof(Rail));
        Nav=Find<ListView>(nameof(Nav));
        MeterHost=Find<Grid>(nameof(MeterHost));
        Prefs=Find<Button>(nameof(Prefs));
        Panel=Find<Border>(nameof(Panel));
        Back=Find<Button>(nameof(Back));
        Heading=Find<TextBlock>(nameof(Heading));
        Search=Find<TextBox>(nameof(Search));
        Palette=Find<Button>(nameof(Palette));
        Tools=Find<StackPanel>(nameof(Tools));
        View=Find<Grid>(nameof(View));
        Status=Find<TextBlock>(nameof(Status));
        Deck=Find<Border>(nameof(Deck));
        ExpandArt=Find<Button>(nameof(ExpandArt));
        Cover=Find<Image>(nameof(Cover));
        Song=Find<TextBlock>(nameof(Song));
        Artist=Find<TextBlock>(nameof(Artist));
        Format=Find<TextBlock>(nameof(Format));
        Badge=Find<Button>(nameof(Badge));
        Mix=Find<Button>(nameof(Mix));
        Prev=Find<Button>(nameof(Prev));
        Play=Find<Button>(nameof(Play));
        Next=Find<Button>(nameof(Next));
        Loop=Find<Button>(nameof(Loop));
        Clock=Find<TextBlock>(nameof(Clock));
        Progress=Find<Slider>(nameof(Progress));
        Duration=Find<TextBlock>(nameof(Duration));
        Mute=Find<Button>(nameof(Mute));
        Volume=Find<Slider>(nameof(Volume));
        Stop=Find<Button>(nameof(Stop));
        Queue=Find<Button>(nameof(Queue));
        Words=Find<Button>(nameof(Words));
        Eq=Find<Button>(nameof(Eq));
        Expand=Find<Button>(nameof(Expand));
    }
}
