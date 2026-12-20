set i 0
while test $i -lt 100
    printf x | cat >/dev/null
    set i (math -s0 "$i + 1")
end
echo "pipe $i"
