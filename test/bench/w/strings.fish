set i 0
set c 0
set s ""
while test $i -lt 20000
    set s "$s"blood
    set c (math -s0 "$c + "(string length -- $s))
    if test (string length -- $s) -ge 500
        set s ""
    end
    set i (math -s0 "$i + 1")
end
echo "strings $c"
