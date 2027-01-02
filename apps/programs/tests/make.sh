#!/bin/bash
# Small real Windows programs for the tests: make.sh FOLDER. Needs mingw-w64, ImageMagick, openssl, osslsigncode, wixl and gcab.
# Everything in them is made up, and who signs them is somebody made here (FOLDER/ca.crt), whom only the test machine trusts.
set -e
mkdir -p "$1"; cd "$1"
font="$(fc-match -f '%{file}' 'Inter:bold')"
convert -size 256x256 xc:none -fill '#2f8fd8' -draw 'roundrectangle 0,0 255,255 60,60' -font "$font" -pointsize 150 -fill white -gravity center -annotate 0 S s.png
for n in 48 32 16; do convert s.png -resize ${n}x$n s$n.png; done
convert s.png s48.png s32.png s16.png s.ico
rc() { cat <<R
#include <windows.h>
1 ICON "s.ico"
1 VERSIONINFO
FILEVERSION 4,2,0,0
PRODUCTVERSION 4,2,0,0
FILETYPE VFT_APP
BEGIN
  BLOCK "StringFileInfo" BEGIN BLOCK "040904b0" BEGIN
    VALUE "CompanyName", "Northfield Software"
    VALUE "FileDescription", "$1"
    VALUE "FileVersion", "4.2.0.0"
    VALUE "OriginalFilename", "$2"
    VALUE "ProductName", "Sketcher"
    VALUE "ProductVersion", "4.2.0.0"
  END END
  BLOCK "VarFileInfo" BEGIN VALUE "Translation", 0x409, 1200 END
END
R
}
printf '#include <windows.h>\nint WINAPI WinMain(HINSTANCE a, HINSTANCE b, LPSTR c, int d) { return MessageBoxA(0, c, "Sketcher", 0); }\n' > small.c
rc 'Sketcher Setup' 'SketcherSetup.exe' > setup.rc; rc 'Sketcher' 'Sketcher.exe' > app.rc
for n in setup app; do x86_64-w64-mingw32-windres $n.rc $n.o; done
x86_64-w64-mingw32-gcc -O1 -s -mwindows small.c setup.o -o setup.exe
x86_64-w64-mingw32-gcc -O1 -s -mwindows small.c app.o -o Sketcher.exe
i686-w64-mingw32-gcc -O1 -s -mwindows small.c -o 'Small 32.exe'

# Who signs: one the test machine is told to trust signs for two others; a third says it's Microsoft and nobody vouches for it.
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.crt -days 3650 -subj '/O=Brackhorn tests/CN=Brackhorn tests' -addext 'basicConstraints=critical,CA:TRUE' 2>/dev/null
who() { openssl req -newkey rsa:2048 -nodes -keyout $1.key -out $1.csr -subj "/O=$2/CN=$2" 2>/dev/null; openssl x509 -req -in $1.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 3650 -out $1.crt -extfile <(printf 'extendedKeyUsage=codeSigning\nbasicConstraints=CA:FALSE\n') 2>/dev/null; cat $1.crt ca.crt > $1.pem; }
who maker 'Northfield Software'; who part 'Microsoft Corporation'
openssl req -x509 -newkey rsa:2048 -nodes -keyout false.key -out false.pem -days 3650 -subj '/O=Microsoft Corporation/CN=Microsoft Corporation' -addext 'extendedKeyUsage=codeSigning' 2>/dev/null
sign() { osslsigncode sign -certs $1.pem -key $1.key -h $2 -in "$3" -out "$4" > /dev/null; }
sign maker sha256 setup.exe 'Sketcher Setup 4.2.exe'; sign maker sha1 setup.exe 'Signed the old way.exe'; sign false sha256 setup.exe "Says it's Microsoft.exe"

cat > plant.wxs <<'W'
<?xml version="1.0"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" UpgradeCode="5b0f5e0a-4c0e-4f3a-9a53-0d3a1c1c7a11" Name="Plant Designer" Version="20.26.1" Manufacturer="Northfield Software" Language="1033">
    <Package InstallerVersion="200" Compressed="yes" Comments="Made up" />
    <Media Id="1" Cabinet="plant.cab" EmbedCab="yes" />
    <Directory Id="TARGETDIR" Name="SourceDir"><Directory Id="ProgramFilesFolder"><Directory Id="INSTALLDIR" Name="Plant Designer">
      <Component Id="Main" Guid="6f0e9f4e-5a6b-4d57-8b57-7c3c1de2b911"><File Id="Plant.exe" Source="Sketcher.exe" Name="Plant.exe" KeyPath="yes" /></Component>
    </Directory></Directory></Directory>
    <Feature Id="All" Level="1"><ComponentRef Id="Main" /></Feature>
  </Product>
</Wix>
W
wixl -o plant.msi plant.wxs
sign maker sha256 plant.msi 'Plant Designer.msi'

# The C++ parts as Microsoft packs them: a program with cabinets behind it, the files in a cabinet inside the second one.
mkdir -p part served; cp Sketcher.exe part/msvcp140.dll_amd64; cp Sketcher.exe part/vcruntime140.dll_amd64; echo u > part/u0
(cd part; gcab -cz a10 msvcp140.dll_amd64 vcruntime140.dll_amd64; gcab -cz ux.cab u0; gcab -cz all.cab a10)
cat setup.exe part/ux.cab part/all.cab > part.exe; sign part sha256 part.exe served/vc_redist.x64.exe
ls -la
