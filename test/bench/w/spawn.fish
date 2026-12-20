set i 0
while test $i -lt 300
    /bin/true
    set i (math -s0 "$i + 1")
end
echo "spawn $i"
