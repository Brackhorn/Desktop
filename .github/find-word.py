"""Where a word is in a picture: x y, or nothing."""
import subprocess, sys
for l in subprocess.run(['tesseract', sys.argv[1], '-', '--psm', '11', 'tsv'], capture_output=True, text=True).stdout.splitlines()[1:]:
    p = l.split('\t')
    if len(p) > 11 and p[11].strip().lower() == sys.argv[2]: print(int(p[6]) + int(p[8]) // 2, int(p[7]) + int(p[9]) // 2); break
