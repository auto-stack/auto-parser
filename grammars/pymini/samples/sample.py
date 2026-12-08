# Mini Python sample exercising indentation stack

def fib(n):
    if n <= 1:
        return n
    elif n == 2:
        return 1
    else:
        return fib(n - 1) + fib(n - 2)

def sum_list(items):
    total = 0
    for item in items:
        if item > 0:
            total = total + item
        else:
            pass
    return total

nums = [1, 2, 3, 4]
ans = sum_list(nums)
