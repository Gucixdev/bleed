n=0
for k in 1 2 3 4 5 6 7 8 9 10; do
    for f in /tmp/g/*; do
        n=$(( n + 1 ))
    done
done
printf 'glob %s\n' "$n"
