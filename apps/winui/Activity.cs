using System.Globalization;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.UI;
namespace TerminalHiFi;

public sealed partial class MainWindow
{
    static readonly CultureInfo Spanish=CultureInfo.GetCultureInfo("es-MX");
    static int Intensity(double ms,double max)=>ms<=0?0:Math.Clamp((int)Math.Ceiling(Math.Sqrt(ms/Math.Max(1,max))*4),1,4);
    static DateTime FirstMonday(DateTime today)=>today.Date.AddDays(-((int)today.DayOfWeek+6)%7-52*7);
    static string ListeningTime(double ms){
        var t=TimeSpan.FromMilliseconds(ms);
        return t.TotalHours>=1?$"{(long)t.TotalHours} h {t.Minutes} min":t.TotalMinutes>=1?$"{(int)t.TotalMinutes} min {t.Seconds} s":$"{(int)t.TotalSeconds} s";
    }
    static SolidColorBrush DayInk(int i)=>Brush(i switch{
        1=>Ink(255,184,229,249),
        2=>Ink(255,99,192,239),
        3=>Ink(255,39,137,209),
        _=>Ink(255,13,84,159),
    });
    static Border Square(int i){
        var tile=new Border{Margin=new Thickness(1.4),CornerRadius=new CornerRadius(2.5),BorderThickness=new Thickness(1),
            BorderBrush=Brush(Ink(49,148,188,232)),Background=i==0?Brush(Microsoft.UI.Colors.Transparent):DayInk(i)};
        return tile;
    }
    FrameworkElement CalendarGrid(JsonElement data){
        var today=DateTime.Today;
        var start=FirstMonday(today);
        var end=today.ToString("yyyy-MM-dd",CultureInfo.InvariantCulture);
        var first=start.ToString("yyyy-MM-dd",CultureInfo.InvariantCulture);
        var days=data.GetProperty("days").EnumerateArray().Where(x=>string.CompareOrdinal(x.S("day"),first)>=0&&string.CompareOrdinal(x.S("day"),end)<=0)
            .ToDictionary(x=>x.S("day"));
        double max=days.Values.Select(x=>x.GetProperty("ms").GetDouble()).DefaultIfEmpty(1).Max();
        var box=Stack(9);
        var chart=new Grid{MinWidth=570,HorizontalAlignment=HorizontalAlignment.Stretch};
        chart.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(36)});
        for(int i=0;i<53;i++)chart.ColumnDefinitions.Add(new ColumnDefinition());
        chart.RowDefinitions.Add(new RowDefinition{Height=new GridLength(25)});
        for(int n=0;n<7;n++)chart.RowDefinitions.Add(new RowDefinition());
        void Cell(FrameworkElement e,int row,int col){Grid.SetRow(e,row);Grid.SetColumn(e,col);chart.Children.Add(e);}
        var labels=new[]{"Lun","Mar","Mié","Jue","Vie","Sáb","Dom"};
        for(int i=0;i<7;i+=2){var day=Label(labels[i],11);day.Opacity=.74;Cell(day,i+1,0);}
        for(int week=0;week<53;week++){
            var monday=start.AddDays(7*week);
            if(monday.Day<=7&&week<51){
                var month=Label(Spanish.DateTimeFormat.GetMonthName(monday.Month)[..3],12);
                month.Opacity=.84;Grid.SetColumnSpan(month,Math.Min(4,53-week));Cell(month,0,week+1);
            }
            for(int day=0;day<7;day++){
                var date=monday.AddDays(day);
                if(date>today)continue;
                string key=date.ToString("yyyy-MM-dd",CultureInfo.InvariantCulture);
                bool found=days.TryGetValue(key,out var item);
                double ms=found?item.GetProperty("ms").GetDouble():0;
                var tile=Square(Intensity(ms,max));
                var detail=date.ToString("dddd d 'de' MMMM 'de' yyyy",Spanish)+" · "+
                    (found?$"{ListeningTime(ms)} · {item.I("tracks")} pistas":"Sin reproducciones");
                ToolTipService.SetToolTip(tile,detail);
                AutomationProperties.SetName(tile,detail);
                Cell(tile,day+1,week+1);
            }
        }
        chart.SizeChanged+=(_,e)=>{var side=(e.NewSize.Width-36)/53;var height=25+side*7;if(Math.Abs(height-chart.ActualHeight)>1)chart.Height=height;};
        chart.Height=102;
        var scroll=Pan(chart);
        scroll.HorizontalContentAlignment=HorizontalAlignment.Stretch;
        scroll.Loaded+=(_,_)=>scroll.ChangeView(scroll.ScrollableWidth,null,null,true);
        box.Children.Add(scroll);
        var legend=Horizontal(2);
        legend.HorizontalAlignment=HorizontalAlignment.Right;
        legend.Children.Add(Label("Menos  ",12));
        for(int n=0;n<=4;n++){var swatch=Square(n);swatch.Width=swatch.Height=12;legend.Children.Add(swatch);}
        legend.Children.Add(Label("  Más",12));
        box.Children.Add(legend);
        return box;
    }
    async Task Home(int rev){
        Heading.Text="Memoria musical";
        Primary("+ Carpeta de música",AddRoot);
        Tool("Abrir archivos",()=>Go("Explorador"));
        Tool("Historial",()=>Go("Historial"));
        var data=await Core.Query(new{op="stats"});
        if(generation!=rev)return;
        var sheet=Sheet();
        var metrics=new Grid{ColumnSpacing=12};
        void Card(string title,string number,string glyph){
            var content=Stack(12);
            var label=Label(title,13,true);label.Opacity=.77;
            content.Children.Add(label);content.Children.Add(Label(number,28,true));
            var inside=new Grid{MinHeight=116};
            content.VerticalAlignment=VerticalAlignment.Center;
            inside.Children.Add(new FontIcon{Glyph=glyph,FontSize=74,Opacity=.095,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Bottom});
            inside.Children.Add(content);
            var card=new Border{Child=inside,CornerRadius=new CornerRadius(13),Padding=new Thickness(14,16,12,8),
                Background=Brush(Ink(22,160,184,205)),BorderBrush=Brush(Ink(46,168,190,211)),BorderThickness=new Thickness(1)};
            Grid.SetColumn(card,metrics.ColumnDefinitions.Count);
            metrics.ColumnDefinitions.Add(new ColumnDefinition());
            metrics.Children.Add(card);
        }
        Card("Tiempo total",ListeningTime(data.GetProperty("total_ms").GetDouble()),"\uE823");
        Card("Pistas reproducidas",data.I("total_tracks").ToString("N0",Spanish),"\uE93C");
        Card("Artistas escuchados",data.I("total_artists").ToString("N0",Spanish),"\uE716");
        metrics.MinWidth=610;
        var cards=Pan(metrics);cards.HorizontalContentAlignment=HorizontalAlignment.Stretch;
        sheet.Children.Add(cards);
        var summary=Label($"{data.S("active_days")} días con música     ·     Racha actual de {data.S("streak")} días",13);
        summary.Opacity=.8;
        Section(sheet,"Tu actividad",summary,CalendarGrid(data),ButtonFor("Ver detalle por día",()=>Go("Actividad")));
        var recent=Stack(5);
        foreach(var x in Core.Get("history").EnumerateArray().Reverse().Take(5)){
            var b=ButtonFor("▷    "+x.S("display_label"),()=>Replay(x));b.HorizontalAlignment=HorizontalAlignment.Stretch;b.HorizontalContentAlignment=HorizontalAlignment.Left;recent.Children.Add(b);
        }
        if(recent.Children.Count>0)Section(sheet,"Escuchado recientemente",recent);
        foreach(var (field,title) in new[]{("artists","Artistas favoritos"),("albums","Álbumes más escuchados")}){
            var top=data.GetProperty(field).EnumerateArray().Select(x=>x[0].ToString()+"    ·    "+ListeningTime(x[1].GetDouble()));
            if(top.Any())Section(sheet,title,Label(string.Join("\n",top)));
        }
    }
}
