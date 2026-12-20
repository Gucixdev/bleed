set i 0
set x 1
set c 0
while test $i -lt 50000
    set x (math -s0 "($x * 48271) % 2147483647")
    set c (math -s0 "($c + $x) % 2147483647")
    set i (math -s0 "$i + 1")
end
echo "arith $c"
