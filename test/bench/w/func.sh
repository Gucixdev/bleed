step() { R=$(( ($1 * 48271) % 2147483647 )); }
i=0
x=1
c=0
while [ "$i" -lt 20000 ]; do
    step "$x"
    x=$R
    c=$(( (c + x) % 2147483647 ))
    i=$(( i + 1 ))
done
printf 'func %s\n' "$c"
