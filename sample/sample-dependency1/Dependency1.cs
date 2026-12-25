using System;
using SampleDependency2;

namespace SampleDependency1
{
    public class CustomFormatter : FormatterBase
    {
        public override string FormatLabel(string key, string value)
        {
            return "{" + key + " => " + value + "}";
        }
    }

    public class OrderItem
    {
        public string Name { get; set; }
        public Money UnitPrice { get; set; }
        public int Quantity { get; set; }

        public Money Total()
        {
            Money acc = new Money(0, UnitPrice.Currency);
            for (int i = 0; i < Quantity; i++)
            {
                acc = acc.Add(UnitPrice);
            }
            return acc;
        }
    }

    public class InvoiceService
    {
        public static readonly string Prefix;

        static InvoiceService()
        {
            Prefix = "INV-" + MathHelper.Banner;
        }

        public string BuildSummary(string customer, int qty)
        {
            OrderItem item = new OrderItem
            {
                Name = "Widget",
                UnitPrice = new Money(1250, "USD"),
                Quantity = qty
            };

            FormatterBase fmt1 = new BracketFormatter();
            FormatterBase fmt2 = new CustomFormatter();

            string caught = "none";
            try
            {
                MathHelper.ThrowSample(42);
            }
            catch (DependencyException ex)
            {
                caught = ex.Message + "#" + ex.Code.ToString();
            }

            int cb1 = MathHelper.ComputeWithCallback(10, v => v + qty);
            int cb2 = MathHelper.DoubleViaInternalDelegate(6);
            int fib = MathHelper.Fibonacci(8);
            int weights = MathHelper.SumWeights();
            string tag = MathHelper.BuildTag(Prefix, Severity.Warning);

            return string.Join(" | ", new string[]
            {
                fmt1.FormatLabel("Customer", customer),
                fmt2.FormatLabel("Total", item.Total().Format()),
                "Tag=" + tag,
                "Fib8=" + fib.ToString(),
                "Weights=" + weights.ToString(),
                "Cb1=" + cb1.ToString(),
                "Cb2=" + cb2.ToString(),
                "Caught=" + caught
            });
        }
    }
}
