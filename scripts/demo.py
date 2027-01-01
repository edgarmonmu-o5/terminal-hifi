# Synthetic metadata, test signals and original LRC lines for the documentation run.
from pathlib import Path
import numpy as np
import soundfile as sf
from mutagen.flac import FLAC
albums = [
    ("Elia Sol","Umbral","Eclipse","Electrónica"),
    ("Luz del Norte","Bosque de niebla","La ventana","Folk"),
    ("Marea Azul","Latitudes","Mar adentro","Ambient"),
    ("Taller Sur","Mediodía","A contraluz","Jazz"),
    ("Nina Alba","En el aire","Días de lluvia","Pop"),
    ("Delta Cinco","Señal continua","Resonancias","Electrónica"),
    ("Isla 27","Casa de sal","Línea de costa","Indie"),
    ("Leo Abril","Papel y tinta","Los márgenes","Piano"),
    ("Onda Mínima","A distancia","Doble reflejo","Ambient"),
    ("Mirador","Fuera de campo","Ruta sur","Indie")
]
other = ["Arrecife","Neblina","Solsticio","Luz oblicua","Dunas","Espuma","Desde aquí","Tránsito","El mapa","Otra orilla","Círculos","Último tren","Equinoccio"]
rate = 48000
rng = np.random.default_rng(148)
noise=rng.normal(size=(rate,2))
freq=np.arange(rate//2+1)+30
pink=np.fft.irfft(np.fft.rfft(noise,axis=0)/np.sqrt(freq[:,None]),axis=0)
pink=pink/max(abs(pink).max(),1e-7)*0.68
for i,(artist,album,single,genre) in enumerate(albums):
    folder=Path('demo')/str(i)
    folder.mkdir(parents=True,exist_ok=True)
    for j in range(7+(i*3)%6):
        path=folder/f"{j+1:02}.flac"
        with sf.SoundFile(str(path),'w',samplerate=rate,channels=2,subtype='PCM_24',format='FLAC') as f:
            length=184+(i*19+j*31)%104
            if j==0 and i in (0,1,2,3):
                f.write(pink)
                for k in range(49): f.write(pink)
                for k in range(47):
                    f.write(pink)
                f.write(np.zeros((rate*(length-97),2)))
            else:
                f.write(np.zeros((rate*(length%30),2)))
                block=np.zeros((rate*30,2))
                for k in range(length//30):
                    f.write(block)
        tag=FLAC(path)
        tag["title"]=single if j==0 else other[(i*5+j)%len(other)]
        for k,v in dict(artist=artist,albumartist=artist,album=album,tracknumber=str(j+1),date=str(2025-i),genre=genre).items():
            tag[k]=v
        tag.save()
Path("demo/1/01.lrc").write_text("""[00:01.00]La calle se quedó dormida
[00:15.00]Bajo un cielo de papel
[00:24.00]La lluvia dibujó caminos
[00:37.00]En el cristal de aquel café
[00:46.00]Y al otro lado de la noche
[00:55.00]Cuando el frío quiso entrar
[01:04.00]Dejé una luz en la ventana
[01:15.00]Para verte regresar
[01:24.00]El viento cruza las montañas
[01:36.00]Antes de llegar al mar
[01:48.00]Se deshace la distancia
[01:57.00]Y vuelve el día a comenzar
""",encoding="utf-8")
