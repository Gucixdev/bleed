function step
    set -g R (math -s0 "($argv[1] * 48271) % 2147483647")
end
set i 0
set x 1
set c 0
while test $i -lt 20000
    step $x
    set x $R
    set c (math -s0 "($c + $x) % 2147483647")
    set i (math -s0 "$i + 1")
end
echo "func $c"
