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
        Heading.Text="";
        var data=await Core.Query(new{op="stats"});
        if(generation!=rev)return;
        var sheet=Sheet();
        var metrics=new Grid{ColumnSpacing=12};
        void Card(string title,string number,string glyph){
            var content=Stack(12);
            var label=Label(title,13,true);label.Opacity=.77;
            content.Children.Add(label);content.Children.Add(Label(number,23,true));
            var inside=new Grid{MinHeight=64};
            content.VerticalAlignment=VerticalAlignment.Center;
            inside.Children.Add(new FontIcon{Glyph=glyph,FontSize=48,Opacity=.095,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Bottom});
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
        metrics.MinWidth=525;
        var cards=Pan(metrics);cards.HorizontalContentAlignment=HorizontalAlignment.Stretch;

        var summary=Label($"{data.S("active_days")} días con música     ·     Racha actual de {data.S("streak")} días",13);
        summary.Opacity=.8;
        Section(sheet,"Tu actividad",cards,summary,CalendarGrid(data));
        var fav=data.GetProperty("favourite");
        if(fav.ValueKind==JsonValueKind.Object){
            var art=new Image{Stretch=Stretch.UniformToFill};
            var tile=new Grid{Width=150,Height=150,CornerRadius=new CornerRadius(10),Background=Brush(Ink(19,164,181,204))};
            tile.Children.Add(new FontIcon{Glyph="\uE93C",FontSize=42,Opacity=.4});
            tile.Children.Add(art);
            int id=fav.I("id");
            var button=new Button{Content=tile,Padding=new Thickness(0),CornerRadius=new CornerRadius(10),IsEnabled=id>0};
            button.Click+=(_,_)=>{album=id;Go("Álbum");};
            var row=new Grid{ColumnSpacing=22};
            row.ColumnDefinitions.Add(new ColumnDefinition{Width=GridLength.Auto});
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.Children.Add(button);
            var info=Stack(6);
            info.VerticalAlignment=VerticalAlignment.Center;
            var caption=Label("Álbum más escuchado",13,true);caption.Opacity=.7;
            info.Children.Add(caption);
            info.Children.Add(Label(fav.S("album"),25,true));
            info.Children.Add(Label(fav.S("artist"),15));
            info.Children.Add(Label(ListeningTime(fav.GetProperty("ms").GetDouble()),13));
            Grid.SetColumn(info,1);row.Children.Add(info);
            sheet.Children.Add(row);
            if(fav.S("path")!="")_ = DisplayFavourite(art,fav.S("path"),rev);
        }
        var ranking=Stack(4);
        int rank=0;
        foreach(var song in data.GetProperty("songs").EnumerateArray()){
            string path=song.S("path");
            var row=new Grid{ColumnSpacing=12};
            foreach(var width in new[]{new GridLength(24),new GridLength(1,GridUnitType.Star),GridLength.Auto})
                row.ColumnDefinitions.Add(new ColumnDefinition{Width=width});
            row.Children.Add(Label((++rank).ToString("00"),13));
            string title=song.S("title");
            if(title=="")title=System.IO.Path.GetFileNameWithoutExtension(path);
            var text=Label(title+"   ·   "+song.S("artist"),14,true);
            text.TextWrapping=TextWrapping.NoWrap;text.TextTrimming=TextTrimming.CharacterEllipsis;
            Grid.SetColumn(text,1);row.Children.Add(text);
            int count=song.I("plays");
            var times=Label(count==1?"1 vez":$"{count:N0} veces",13);times.Opacity=.75;
            Grid.SetColumn(times,2);row.Children.Add(times);
            var item=new Button{Content=row,HorizontalContentAlignment=HorizontalAlignment.Stretch,HorizontalAlignment=HorizontalAlignment.Stretch,
                BorderThickness=new Thickness(0),Background=Brush(Microsoft.UI.Colors.Transparent),Padding=new Thickness(6,10,6,10)};
            item.Click+=(_,_)=>Replay(song);
            ranking.Children.Add(item);
        }
        if(rank==0)ranking.Children.Add(Label("Aquí aparecerán las canciones que escuches a partir de ahora.",14));
        Section(sheet,"Canciones más escuchadas",ranking);
    }
    async Task DisplayFavourite(Image image,string path,int rev){
        var source=await Art(path,true);
        if(!closing&&generation==rev)image.Source=source;
    }
}
