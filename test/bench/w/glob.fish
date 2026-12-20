set n 0
for k in 1 2 3 4 5 6 7 8 9 10
    for f in /tmp/g/*
        set n (math -s0 "$n + 1")
    end
end
echo "glob $n"
