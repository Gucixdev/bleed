i=0
while [ "$i" -lt 100 ]; do
    printf x | cat >/dev/null
    i=$(( i + 1 ))
done
printf 'pipe %s\n' "$i"
