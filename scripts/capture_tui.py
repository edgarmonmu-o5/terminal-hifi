# Capture the live Linux VTE terminal surface in the isolated display.
import os,sys,gi
from pathlib import Path
gi.require_version("Gtk","3.0")
gi.require_version("Vte","2.91")
from gi.repository import Gdk,Gtk,Vte,Pango,GLib
w=Gtk.Window()
term=Vte.Terminal()
term.set_font(Pango.FontDescription("DejaVu Sans Mono 12"))
def color(s):
    c=Gdk.RGBA()
    c.parse(s)
    return c
term.set_color_foreground(color("#f4f7fa"))
term.set_color_background(color("#071324"))
term.set_colors(color("#f4f7fa"),color("#071324"),[color("#"+s) for s in (
    "071324 d35e69 53d8a1 f5c66f 609cf0 b499e7 4bcbeb c9d3e4 "
    "899ebc ff8d88 8aedb3 ffdb98 aacaff dcc3fc 87e7ff ffffff").split()])
term.set_size(148,44)
w.add(term)
w.set_resizable(False)
w.show_all()
def snap(name):
    vw=term.get_window()
    pix=Gdk.pixbuf_get_from_window(vw,0,0,vw.get_width(),vw.get_height())
    pix.savev("shots/"+name+".png","png",[],[])
    return False
def send(data):
    term.feed_child(data)
    return False
term.spawn_sync(Vte.PtyFlags.DEFAULT,os.getcwd(),[
    os.path.abspath("target/debug/terminal-hifi"),"--device","null","--dsp"]+sys.argv[1:],
    [k+"="+v for k,v in os.environ.items()],GLib.SpawnFlags.DEFAULT,None,None,None)
for i in range(13):
    GLib.timeout_add(1500+i*260,send,b"\x1b[C")
GLib.timeout_add(7050,snap,"terminal")
GLib.timeout_add(8100,send,b"e")
GLib.timeout_add(9200,snap,"terminal-eq")
GLib.timeout_add(9600,send,b"eq")
GLib.timeout_add(10300,Gtk.main_quit)
Gtk.main()
