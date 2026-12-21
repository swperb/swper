import argparse


def c_to_f(celsius):
    return celsius * 9 / 5 + 32


def main():
    parser = argparse.ArgumentParser(description="Convert Celsius to Fahrenheit.")
    parser.add_argument("value", type=float)
    args = parser.parse_args()
    print(f"{c_to_f(args.value):g}")


if __name__ == "__main__":
    main()
