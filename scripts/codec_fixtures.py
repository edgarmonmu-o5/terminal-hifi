"""Generate short local test signals. Requires ffmpeg and wavpack."""
import os
from pathlib import Path
import subprocess
import sys
from struct import pack

folder = Path(sys.argv[1])
folder.mkdir(exist_ok=False)
os.chdir(folder)
subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","sine=frequency=1000:sample_rate=48000:duration=0.5","-ac","2","tone.wav"],check=True)
subprocess.run(["ffmpeg","-v","error","-i","tone.wav","-c:a","libopus","tone.opus"],check=True)
subprocess.run(["ffmpeg","-v","error","-i","tone.wav","tone.flac"],check=True)
subprocess.run(["wavpack","-q","tone.wav"],check=True)

# DSD64 stereo. The DST container uses ten valid raw-mode DSTF frames.
def chunk(k,b):return k+pack('>Q',len(b))+b+b'\x00'*(len(b)%2)
for compressed in (0,1):
 kind=b'DST ' if compressed else b'DSD '
 prop=b'SND '+chunk(b'FS  ',pack('>I',2822400))+chunk(b'CHNL',b'\0\2SLFTSRGT')+chunk(b'CMPR',kind+b'\x03DST')
 body=chunk(b'FVER',pack('>I',0x01050000))+chunk(b'PROP',prop)
 data=b'\x69'*9408
 body+=chunk(kind,chunk(b'FRTE',pack('>IH',10,75))+chunk(b'DSTF',b'\0'+data)*10 if compressed else data*10)
 open('dst.dff' if compressed else 'dsd.dff','wb').write(chunk(b'FRM8',b'DSD '+body))
subprocess.run(["wavpack","-q","dsd.dff"],check=True)
