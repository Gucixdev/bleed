i=0
c=0
s=""
while [ "$i" -lt 20000 ]; do
    s="$s""blood"
    c=$(( c + ${#s} ))
    if [ "${#s}" -ge 500 ]; then
        s=""
    fi
    i=$(( i + 1 ))
done
printf 'strings %s\n' "$c"
