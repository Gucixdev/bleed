step() { printf '%s\n' "$(( ($1 * 48271) % 2147483647 ))"; }
i=0
x=1
c=0
while [ "$i" -lt 2000 ]; do
    x=$(step "$x")
    c=$(( (c + x) % 2147483647 ))
    i=$(( i + 1 ))
done
printf 'funcsub %s\n' "$c"
