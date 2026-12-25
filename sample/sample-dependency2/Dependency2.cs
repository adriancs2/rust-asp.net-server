using System;

namespace SampleDependency2
{
    public enum Severity
    {
        Info = 1,
        Warning = 2,
        Error = 3
    }

    public struct Money
    {
        public int Cents;
        public string Currency;

        public Money(int cents, string currency)
        {
            Cents = cents;
            Currency = currency;
        }

        public Money Add(Money other)
        {
            return new Money(Cents + other.Cents, Currency);
        }

        public string Format()
        {
            return string.Format("{0} {1}.{2:D2}", Currency, Cents / 100, Math.Abs(Cents % 100));
        }
    }

    public class DependencyException : Exception
    {
        public int Code { get; private set; }

        public DependencyException(int code, string message) : base(message)
        {
            Code = code;
        }
    }

    public class FormatterBase
    {
        public virtual string FormatLabel(string key, string value)
        {
            return key + "=" + value;
        }
    }

    public class BracketFormatter : FormatterBase
    {
        public override string FormatLabel(string key, string value)
        {
            return "[" + key + ": " + value + "]";
        }
    }

    public static class MathHelper
    {
        public static readonly int[] Weights = new int[] { 2, 3, 5, 7, 11 };
        public static readonly string Banner;

        static MathHelper()
        {
            Banner = "Dep2Ready";
        }

        public static int SumWeights()
        {
            int total = 0;
            for (int i = 0; i < Weights.Length; i++)
            {
                total += Weights[i];
            }
            return total;
        }

        public static int Fibonacci(int n)
        {
            if (n <= 1) return n;
            int a = 0;
            int b = 1;
            for (int i = 2; i <= n; i++)
            {
                int next = a + b;
                a = b;
                b = next;
            }
            return b;
        }

        public static string BuildTag(string prefix, Severity level)
        {
            return prefix + ":" + level.ToString() + "(" + ((int)level).ToString() + ")";
        }

        public static int ComputeWithCallback(int x, Func<int, int> transform)
        {
            return transform(x) + 1;
        }

        public static int DoubleViaInternalDelegate(int x)
        {
            Func<int, int> doubler = v => v * 2;
            return ComputeWithCallback(x, doubler);
        }

        public static void ThrowSample(int code)
        {
            throw new DependencyException(code, "Dep2Error:" + code.ToString());
        }
    }
}
