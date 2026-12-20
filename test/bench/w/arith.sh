i=0
x=1
c=0
while [ "$i" -lt 50000 ]; do
    x=$(( (x * 48271) % 2147483647 ))
    c=$(( (c + x) % 2147483647 ))
    i=$(( i + 1 ))
done
printf 'arith %s\n' "$c"
