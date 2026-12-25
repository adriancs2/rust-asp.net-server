using System;
using System.Collections;
using System.ComponentModel;
using System.Web.UI;
using System.Web.UI.WebControls;

namespace ClassASPNET.Controls
{
    /// <summary>A rendered control: writes its own tag, attributes and contents.</summary>
    [ToolboxData("<{0}:StatusBadge runat=\"server\" />")]
    public class StatusBadge : WebControl
    {
        public StatusBadge() : base(HtmlTextWriterTag.Span) { }

        [DefaultValue("Ready")]
        public string Status
        {
            get { return (string)ViewState["Status"] ?? "Ready"; }
            set { ViewState["Status"] = value; }
        }

        public int Level
        {
            get { object value = ViewState["Level"]; return value == null ? 1 : (int)value; }
            set { ViewState["Level"] = value; }
        }

        protected override void AddAttributesToRender(HtmlTextWriter writer)
        {
            base.AddAttributesToRender(writer);
            writer.AddAttribute("data-level", Level.ToString());
        }

        protected override void RenderContents(HtmlTextWriter writer)
        {
            writer.AddAttribute(HtmlTextWriterAttribute.Class, "fa-solid fa-circle-info");
            writer.RenderBeginTag(HtmlTextWriterTag.I);
            writer.RenderEndTag();
            writer.Write(" ");
            writer.WriteEncodedText(Status);
        }
    }

    /// <summary>A composite control: builds children, bubbles their events and exposes its own.</summary>
    public class QuantityPicker : CompositeControl
    {
        private TextBox box;
        private Button more;
        private Button less;

        public event EventHandler QuantityChanged;

        public int Quantity
        {
            get { EnsureChildControls(); int value; return int.TryParse(box.Text, out value) ? value : 0; }
            set { EnsureChildControls(); box.Text = value.ToString(); }
        }

        protected override void CreateChildControls()
        {
            Controls.Clear();
            less = new Button { ID = "less", Text = "-", CommandName = "Step", CommandArgument = "-1", CssClass = "btn-plain", CausesValidation = false };
            box = new TextBox { ID = "box", Text = "1", Columns = 4 };
            more = new Button { ID = "more", Text = "+", CommandName = "Step", CommandArgument = "1", CssClass = "btn-plain", CausesValidation = false };
            Controls.Add(less);
            Controls.Add(new LiteralControl(" "));
            Controls.Add(box);
            Controls.Add(new LiteralControl(" "));
            Controls.Add(more);
        }

        protected override bool OnBubbleEvent(object source, EventArgs args)
        {
            CommandEventArgs command = args as CommandEventArgs;
            if (command == null || command.CommandName != "Step")
                return false;
            Quantity = Math.Max(0, Quantity + int.Parse((string)command.CommandArgument));
            OnQuantityChanged(EventArgs.Empty);
            return true;
        }

        protected virtual void OnQuantityChanged(EventArgs e)
        {
            if (QuantityChanged != null)
                QuantityChanged(this, e);
        }
    }

    public class PanelContainer : Control, INamingContainer
    {
        public PanelContainer(string heading) { Heading = heading; }
        public string Heading { get; private set; }
    }

    /// <summary>A templated control with a data-bindable container.</summary>
    [ParseChildren(true), PersistChildren(false)]
    public class TitledPanel : Control, INamingContainer
    {
        public string Heading { get; set; }

        [PersistenceMode(PersistenceMode.InnerProperty), TemplateContainer(typeof(PanelContainer))]
        public ITemplate BodyTemplate { get; set; }

        protected override void CreateChildControls()
        {
            Controls.Clear();
            if (BodyTemplate == null)
                return;
            PanelContainer container = new PanelContainer(Heading);
            BodyTemplate.InstantiateIn(container);
            Controls.Add(new LiteralControl("<div class=\"box\">"));
            Controls.Add(container);
            Controls.Add(new LiteralControl("</div>"));
        }

        public override void DataBind()
        {
            EnsureChildControls();
            base.DataBind();
        }

        protected override void Render(HtmlTextWriter writer)
        {
            EnsureChildControls();
            RenderChildren(writer);
        }
    }

    /// <summary>Handles postback data and postback events directly, without child controls.</summary>
    public class RatingInput : WebControl, IPostBackDataHandler, IPostBackEventHandler
    {
        public event EventHandler Changed;
        public event EventHandler Cleared;

        public RatingInput() : base(HtmlTextWriterTag.Span) { }

        public int Value { get; set; }

        protected override void OnInit(EventArgs e)
        {
            base.OnInit(e);
            Page.RegisterRequiresControlState(this);
        }

        protected override object SaveControlState()
        {
            return new Pair(base.SaveControlState(), Value);
        }

        protected override void LoadControlState(object savedState)
        {
            Pair pair = (Pair)savedState;
            base.LoadControlState(pair.First);
            Value = (int)pair.Second;
        }

        public bool LoadPostData(string postDataKey, System.Collections.Specialized.NameValueCollection postCollection)
        {
            int posted;
            if (!int.TryParse(postCollection[postDataKey], out posted) || posted == Value)
                return false;
            Value = posted;
            return true;
        }

        public void RaisePostDataChangedEvent()
        {
            if (Changed != null)
                Changed(this, EventArgs.Empty);
        }

        public void RaisePostBackEvent(string eventArgument)
        {
            Value = 0;
            if (Cleared != null)
                Cleared(this, EventArgs.Empty);
        }

        protected override void RenderContents(HtmlTextWriter writer)
        {
            for (int i = 1; i <= 5; i++)
            {
                writer.Write("<label><input type=\"radio\" name=\"{0}\" value=\"{1}\"{2} />{1}</label> ", UniqueID, i, i == Value ? " checked=\"checked\"" : "");
            }
            writer.Write("<a href=\"{0}\">Clear</a>", Page.ClientScript.GetPostBackClientHyperlink(this, "clear"));
        }
    }
}
