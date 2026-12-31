global using System;
global using System.Linq;
global using System.Collections.Generic;
global using System.Threading.Tasks;
global using System.Text.Json;
global using Microsoft.UI.Xaml;
global using Microsoft.UI.Xaml.Controls;
global using Microsoft.UI.Xaml.Media;
global using Microsoft.UI.Xaml.Media.Imaging;
global using Microsoft.UI.Xaml.Input;
using System.Runtime.InteropServices;
using System.Text;
namespace TerminalHiFi;

// The UI thread owns the controller. Only stateless catalog/cover requests
// are dispatched to a worker. Every string is released by its own allocator.
internal static unsafe class Core
{
    static JsonElement Read(byte* ptr)
    {
        if(ptr==null)throw new InvalidOperationException("Respuesta nula del reproductor");
        try
        {
            using var doc=JsonDocument.Parse(Marshal.PtrToStringUTF8((IntPtr)ptr)!);
            var root=doc.RootElement;
            if(root.TryGetProperty("error",out var error)) throw new InvalidOperationException(error.GetString());
            return root.GetProperty("value").Clone();
        }
        finally { Native.thfi_free(ptr); }
    }
    public static void Start(IntPtr hwnd)
    {
        if(Native.thfi_version()!=1)throw new InvalidOperationException("DLL incompatible");
        Read(Native.thfi_open((ulong)hwnd.ToInt64()));
    }
    public static JsonElement Call(object request,bool query=false)
    {
        byte[] bytes=JsonSerializer.SerializeToUtf8Bytes(request);
        fixed(byte* p=bytes)return Read(Native.thfi_request(p,(uint)bytes.Length,query?(byte)1:(byte)0));
    }
    public static JsonElement Cmd(string text)=>Call(new{op="command",text});
    public static JsonElement Get(string op)=>Call(new{op});
    public static Task<JsonElement> Query(object request)=>Task.Run(()=>Call(request,true));
    public static bool Poll(float[] data)
    {
        fixed(float* p=data)return Native.thfi_poll(p,(uint)data.Length)==0;
    }
    public static string S(this JsonElement v,string key)=>v.ValueKind==JsonValueKind.Object&&v.TryGetProperty(key,out var s)?s.ToString():"";
    public static int I(this JsonElement v,string key)=>int.TryParse(v.S(key),out var n)?n:0;
    public static bool B(this JsonElement v,string key)=>v.TryGetProperty(key,out var b)&&b.ValueKind==JsonValueKind.True;
    public static string Clock(double sec)=>TimeSpan.FromSeconds(Math.Max(0,sec)).ToString(sec>=3600?@"h\:mm\:ss":@"mm\:ss");
}
